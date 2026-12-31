"""List open speech and text models released since a date, one row per original model.

Reads only public Hugging Face metadata. Repackaged copies (GGUF, MLX, Core ML)
are folded into the model they convert, so a release is judged once.
"""

import argparse
import json
import logging
import re
import time
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

log = logging.getLogger("model-sweep")
HUB = "https://huggingface.co/api/models"
FIELDS = "".join(
    "&expand[]=" + field
    for field in ("createdAt", "tags", "safetensors", "downloads", "likes", "pipeline_tag", "gated", "sha")
)
# General text models rarely name Russian or translation in their tags, so
# they are found by publisher; speech models are found by task.
TEXT_PUBLISHERS = [
    "nvidia",
    "google",
    "Qwen",
    "mistralai",
    "meta-llama",
    "microsoft",
    "ibm-granite",
    "tencent",
    "CohereLabs",
    "allenai",
    "deepseek-ai",
    "zai-org",
    "moonshotai",
    "baidu",
    "internlm",
    "stepfun-ai",
    "openbmb",
    "LiquidAI",
    "HuggingFaceTB",
    "swiss-ai",
    "utter-project",
    "Unbabel",
    "ByteDance-Seed",
    "IndexTeam",
    "inclusionAI",
    "XiaomiMiMo",
    "openai",
    "apple",
    "ServiceNow-AI",
    "ai-sage",
    "yandex",
    "t-tech",
]
TEXT_TASKS = {"text-generation", "image-text-to-text", "any-to-any", "translation"}
SPEECH_TASK = "automatic-speech-recognition"
# About 8 GB of 4-bit weights, the largest peak product.md allows.
MAX_PARAMETERS = 16e9
MAC_TAGS = {"mlx", "coreml"}


def get(url):
    log.info("GET %s", url)
    try:
        response = urllib.request.urlopen(url, timeout=60)
    except urllib.error.HTTPError as error:
        if error.code != 429:
            raise
        # The Hub allows 500 requests per five minutes and says when that resets.
        wait = int(re.search(r"t=(\d+)", error.headers["ratelimit"])[1]) + 1
        log.warning("rate limited, retrying in %s s", wait)
        time.sleep(wait)
        return get(url)
    with response:
        body = json.load(response)
        following = re.search(r'<([^>]+)>; rel="next"', response.headers.get("link") or "")
    log.info("received %s", f"{len(body)} listings" if isinstance(body, list) else body.get("id"))
    return body, following and following[1]


def listings(query, since):
    url = f"{HUB}?{query}&sort=createdAt&direction=-1&limit=1000{FIELDS}"
    while url:
        page, url = get(url)
        for model in page:
            if model["createdAt"][:10] < since:
                return
            yield model


def collect(queries, since):
    with ThreadPoolExecutor(8) as pool:
        pages = pool.map(lambda query: list(listings(query, since)), queries)
        return {model["id"]: model for page in pages for model in page}


def tagged(model, prefix):
    """The rest of the first tag with this prefix, or None."""
    return next((tag.removeprefix(prefix) for tag in model["tags"] if tag.startswith(prefix)), None)


def original(model):
    """The repository this one repackages, or its own id."""
    return tagged(model, "base_model:quantized:") or model["id"]


def fold(models):
    groups = {}
    for model in models.values():
        root, seen = original(model), {model["id"]}
        while root in models and root not in seen:
            seen.add(root)
            root = original(models[root])
        groups.setdefault(root, []).append(model)
    return groups


def screen(kind, row, tags):
    """The mechanical reason this model cannot ship, or None."""
    if re.search(r"(^|-)nc(-|$)|noncommercial|non-commercial", row["license"] or ""):
        return "noncommercial license"
    if (row["parameters"] or 0) > MAX_PARAMETERS:
        return "too large"
    if kind == "speech" and not ({"ru", "en"} <= tags or "multilingual" in tags):
        return "no Russian and English"
    return None


def describe(root, copies, models):
    """The row to report, and every tag its copies carry."""
    base = models.get(root)
    if base is None:
        try:
            base, _ = get(f"{HUB}/{urllib.parse.quote(root)}?{FIELDS[1:]}")
        except urllib.error.HTTPError as error:
            if error.code not in (401, 404):
                raise
            # A private or deleted original: judge it by its most used copy.
            log.warning("%s is not public (%s)", root, error.code)
            base = max(copies, key=lambda model: model["downloads"])
    runnable = [
        {"id": model["id"], "sha": model["sha"], "tags": sorted(tags)}
        for model in copies
        if (tags := MAC_TAGS & set(model["tags"]))
    ]
    everyone = {model["id"]: model for model in [base, *copies]}.values()
    row = {
        "model": root,
        "created": base["createdAt"][:10],
        "sha": base["sha"],
        "task": base.get("pipeline_tag"),
        "license": tagged(base, "license:"),
        "gated": base.get("gated"),
        "parameters": (base.get("safetensors") or {}).get("total"),
        "likes": sum(model["likes"] for model in everyone),
        "downloads": sum(model["downloads"] for model in everyone),
        "finetuneOf": tagged(base, "base_model:finetune:"),
        "macCopies": runnable,
    }
    return row, {tag for model in everyone for tag in model["tags"]}


def popular(copies):
    return sum(model["likes"] for model in copies) >= 5 or sum(model["downloads"] for model in copies) >= 500


def judge(kind, models, since, ledger):
    groups = fold(models)
    fresh = {root: copies for root, copies in groups.items() if root not in ledger}
    wanted = {root: copies for root, copies in fresh.items() if popular(copies)}
    with ThreadPoolExecutor(8) as pool:
        described = list(pool.map(lambda item: describe(*item, models), wanted.items()))
    rows, screened = [], {}
    for row, tags in described:
        # An older model is news only when somebody has just made it run on a Mac.
        stale = row["created"] < since and not row["macCopies"]
        reason = "older, no new Mac build" if stale else screen(kind, row, tags)
        if reason:
            screened.setdefault(reason, []).append(row["model"])
        else:
            rows.append(row)
    rows.sort(key=lambda row: (row["likes"], row["downloads"]), reverse=True)
    return {
        "listed": len(models),
        "decidedEarlier": {root: ledger[root] for root in groups if root in ledger},
        "unpopular": len(fresh) - len(wanted),
        "screened": screened,
        "models": rows,
    }


def sweep(since, ledger):
    publishers = ["author=" + name for name in (*TEXT_PUBLISHERS, "mlx-community")]
    text = collect([*publishers, "pipeline_tag=translation"], since)
    text = {name: model for name, model in text.items() if model.get("pipeline_tag") in TEXT_TASKS}
    speech = collect(["pipeline_tag=" + SPEECH_TASK], since)
    return {"speech": judge("speech", speech, since, ledger), "text": judge("text", text, since, ledger)}


def shipping(inputs):
    """Every pinned repository with its current upstream revision."""
    pins = inputs["pins"]
    with ThreadPoolExecutor(8) as pool:
        current = pool.map(lambda pin: get(f"{HUB}/{pin['repository']}")[0]["sha"], pins)
    return [
        {"repository": pin["repository"], "pinned": pin["revision"], "current": sha}
        for pin, sha in zip(pins, current, strict=True)
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--since", required=True, help="first creation date to include, YYYY-MM-DD")
    parser.add_argument("--inputs", type=Path, required=True, help="output of the model_benchmark_inputs example")
    parser.add_argument("--ledger", type=Path, help="JSON file whose `models` object holds earlier decisions")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")
    ledger = json.loads(args.ledger.read_text())["models"] if args.ledger else {}
    report = {"since": args.since, "shipping": shipping(json.loads(args.inputs.read_text()))}
    report |= sweep(args.since, ledger)
    args.output.write_text(json.dumps(report, ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()
