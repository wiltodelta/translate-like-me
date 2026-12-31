# /// script
# requires-python = "==3.13.*"
# dependencies = ["mlx-lm==0.32.2", "mlx-vlm==0.8.6"]
# ///
"""Run one local model over the app's Translation and Rewrite cases.

A shipping model gets the exact prompt the app builds; a candidate gets the same
instructions through its own chat template. Grading is by reading the outputs.
"""

import argparse
import json
import logging
import statistics
import time
from pathlib import Path

log = logging.getLogger("benchmark-text")
# What LocalEngine.swift samples Translation and Rewrite with.
TEMPERATURE, TOP_P = 0.3, 0.95


def load(path, vlm):
    if vlm:
        import mlx_vlm

        model, processor = mlx_vlm.load(path)
        return model, processor, getattr(processor, "tokenizer", processor)
    import mlx_lm

    model, tokenizer = mlx_lm.load(path)
    return model, tokenizer, tokenizer


def generator(model, processor, tokenizer, spec):
    """A function from prompt and token limit to the finished text, sampled as the app samples."""
    bias = {tokenizer.convert_tokens_to_ids(token): -1e9 for token in spec["mask"]}
    if None in bias or getattr(tokenizer, "unk_token_id", None) in bias:
        raise ValueError(f"A masked token is not in the vocabulary: {spec['mask']}")

    def stream(prompt, limit):
        if spec["vlm"]:
            import mlx_vlm

            options = {"logit_bias": bias} if bias else {}
            return mlx_vlm.stream_generate(
                model, processor, prompt, max_tokens=limit, temperature=TEMPERATURE, top_p=TOP_P, **options
            )
        import mlx_lm
        from mlx_lm.sample_utils import make_logits_processors, make_sampler

        return mlx_lm.stream_generate(
            model,
            tokenizer,
            prompt,
            max_tokens=limit,
            sampler=make_sampler(temp=TEMPERATURE, top_p=TOP_P),
            logits_processors=make_logits_processors(logit_bias=bias) if bias else None,
        )

    def generate(prompt, limit):
        text = ""
        for response in stream(prompt, limit):
            text += response.text
            if any(stop in text for stop in spec["stops"]):
                break
        for stop in spec["stops"]:
            text = text.split(stop)[0]
        return text.strip()

    return generate


def prompts(item, shipping, tokenizer):
    if shipping:
        return item["shipping"][shipping]["prompt"], item["shipping"][shipping]["retryPrompt"]

    def chat(system):
        messages = [{"role": "system", "content": system}, {"role": "user", "content": item["case"]["text"]}]
        return tokenizer.apply_chat_template(
            messages, tokenize=False, add_generation_prompt=True, enable_thinking=False
        )

    return chat(item["system"]), item["reversedSystem"] and chat(item["reversedSystem"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inputs", type=Path, required=True, help="output of the model_benchmark_inputs example")
    parser.add_argument("--model", type=Path, required=True, help="local folder with the MLX weights")
    parser.add_argument("--shipping", help="id of the shipping model this folder holds")
    parser.add_argument("--vlm", action="store_true", help="load a candidate through mlx-vlm")
    parser.add_argument("--mask", nargs="*", default=[], help="tokens a candidate must never emit")
    parser.add_argument("--stops", nargs="*", default=[], help="extra end markers of a candidate")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")

    import mlx.core as mx

    inputs = json.loads(args.inputs.read_text())
    spec = {"vlm": args.vlm, "mask": args.mask, "stops": args.stops}
    if args.shipping:
        spec = next(model for model in inputs["textModels"] if model["id"] == args.shipping)
    model, processor, tokenizer = load(str(args.model), spec["vlm"])
    generate = generator(model, processor, tokenizer, spec)
    generate(prompts(inputs["cases"][0], args.shipping, tokenizer)[0], 16)

    rows = []
    for run in range(args.runs):
        for item in inputs["cases"]:
            case = item["case"]
            prompt, retry = prompts(item, args.shipping, tokenizer)
            began = time.perf_counter()
            text = generate(prompt, item["maxTokens"])
            # As Translator::translate_locally does.
            echoed = retry is not None and text.lower() == case["text"].strip().lower()
            if echoed:
                text = generate(retry, item["maxTokens"])
            seconds = round(time.perf_counter() - began, 3)
            rows.append({"case": case["id"], "run": run, "text": text, "echoed": echoed, "seconds": seconds})
            log.info("run %s %s %.2f s", run, case["id"], seconds)
    report = {
        "model": args.shipping or args.model.name,
        "medianSeconds": statistics.median(row["seconds"] for row in rows),
        "peakGB": round(mx.get_peak_memory() / 1e9, 2),
        "echoes": sum(row["echoed"] for row in rows),
        "rows": rows,
    }
    args.output.write_text(json.dumps(report, ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()
