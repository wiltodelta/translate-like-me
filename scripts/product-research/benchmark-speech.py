# /// script
# requires-python = "==3.13.*"
# dependencies = ["mlx-audio==0.6.13", "jiwer==4.0.0", "pyarrow", "scipy", "soundfile"]
# ///
"""Compare speech models on 100 pinned public clips (FLEURS ru and en, a Russian podcast)
and on dictated phone numbers, order numbers and amounts in macOS voices.

`prepare` downloads the clips, `run` transcribes them with one MLX model, and
`score` compares every transcript file with a baseline. A model that mlx-audio
cannot load needs its own runner writing the same rows; `score` reads them alike.
The podcast has no declared license: transcripts and references stay local.
"""

import argparse
import importlib.util
import json
import logging
import re
import statistics
import subprocess
import time
from pathlib import Path

log = logging.getLogger("benchmark-speech")
SPEC = importlib.util.spec_from_file_location("natural", Path(__file__).parents[1] / "benchmark-natural-asr.py")
natural = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(natural)
RATE = 16000
NUMBERS = {
    ("Daniel", "Karen", "Moira", "Rishi", "Tessa", "Kathy"): [
        "The invoice is $4,599.50 and it's due on March 3rd, 2027.",
        "Call me at 415-555-0132 after 6:45 pm.",
        "The order number is 7731-4902.",
        "Please pay $1,275 by Friday.",
        "The total comes to $18,340 for 26 licenses.",
    ],
    ("Milena",): [
        "Позвони мне по номеру 8 916 555 01 32 после обеда.",
        "Номер заказа 7731, вес 18,6 килограмма.",
        "Счёт на 4599 рублей 50 копеек надо оплатить до пятницы.",
        "Мы подняли цену с 1990 до 2490 рублей.",
        "Рейс вылетает в 7:15 из терминала 2.",
    ],
}


def number_clips(work):
    cases = []
    for voices, sentences in NUMBERS.items():
        for voice in voices:
            for index, text in enumerate(sentences):
                file = work / "raw" / f"number-{voice}-{index}.wav"
                subprocess.run(["say", "-v", voice, "-o", file, f"--data-format=LEF32@{RATE}", text], check=True)
                cases.append({"id": file.stem, "file": str(file), "expected": text, "group": "numbers"})
    return cases


def prepare(args):
    import numpy as np
    import soundfile as sf
    from scipy.signal import resample_poly

    args.work.mkdir(parents=True, exist_ok=True)
    cases = [case for case in natural.corpus(args.work) if case["group"] != "calibration"]
    cases += number_clips(args.work)
    for case in cases:
        samples, rate = sf.read(case["file"], dtype="float32")
        if samples.ndim > 1:
            samples = samples.mean(axis=1)
        if rate != RATE:
            samples = resample_poly(samples, RATE, rate).astype("float32")
        # The app's padding: at least a second of audio, then half a second of quiet.
        samples = np.pad(samples, (0, max(0, RATE - len(samples)) + RATE // 2))
        sf.write(case["file"], samples, RATE, subtype="FLOAT")
        case["seconds"] = len(samples) / RATE
    natural.write(args.work / "prepared.json", cases)


def stage_fluid(folder):
    """mlx-audio expects one weights file and a quantized config; the export names them otherwise."""
    weights = folder / "model.8bit.safetensors"
    if weights.exists():
        weights.rename(folder / "model.safetensors")
        config = json.loads((folder / "config.json").read_text())
        config |= {"model_type": "fluid_speech", "quantization": {"group_size": 64, "bits": 8}}
        (folder / "config.json").write_text(json.dumps(config))


def run(args):
    import mlx.core as mx
    import soundfile as sf
    from mlx_audio.stt import load

    stage_fluid(args.model)
    model = load(str(args.model))
    rows = []
    for case in json.loads((args.work / "prepared.json").read_text()):
        samples, _ = sf.read(case["file"], dtype="float32")
        began = time.perf_counter()
        text = model.generate(mx.array(samples), **args.options).text
        mx.synchronize()
        rows.append({"case": case["id"], "text": text, "seconds": round(time.perf_counter() - began, 3)})
        log.info("%s %.2f s", case["id"], rows[-1]["seconds"])
    natural.write(args.output, {"peakGB": round(mx.get_peak_memory() / 1e9, 2), "rows": rows})


def digits(text):
    return re.sub(r"\D", "", text)


def read_transcripts(file, cases):
    """The report, its rows by clip, and each clip's word errors, or 1 when a number clip's digits differ."""
    import jiwer

    report = json.loads(file.read_text())
    rows = {row["case"]: row for row in report["rows"]}
    if set(rows) != set(cases):
        raise ValueError(f"{file} does not cover the prepared clips")
    errors = {}
    for name, case in cases.items():
        if case["group"] == "numbers":
            errors[name] = int(digits(case["expected"]) != digits(rows[name]["text"]))
            continue
        result = jiwer.process_words(natural.normalize(case["expected"]), natural.normalize(rows[name]["text"]))
        errors[name] = result.substitutions + result.deletions + result.insertions
    return report, rows, errors


def score(args):
    from scipy.stats import binomtest

    cases = {case["id"]: case for case in json.loads((args.work / "prepared.json").read_text())}
    baseline = read_transcripts(args.baseline, cases)[2]
    summary = {}
    for file in [args.baseline, *args.candidates]:
        report, rows, errors = read_transcripts(file, cases)
        groups = {}
        for group in sorted({case["group"] for case in cases.values()}):
            names = [name for name in cases if cases[name]["group"] == group]
            change = [errors[name] - baseline[name] for name in names]
            better, worse = sum(delta < 0 for delta in change), sum(delta > 0 for delta in change)
            if group == "numbers":
                accuracy = {"wrongDigits": {name: rows[name]["text"] for name in names if errors[name]}}
            else:
                words = sum(len(natural.normalize(cases[name]["expected"]).split()) for name in names)
                accuracy = {"wer": round(100 * sum(errors[name] for name in names) / words, 2)}
            groups[group] = accuracy | {
                "medianSeconds": statistics.median(rows[name]["seconds"] for name in names),
                "better": better,
                "worse": worse,
                "p": round(binomtest(better, better + worse).pvalue, 4) if better + worse else 1.0,
            }
        summary[file.stem] = {
            "peakGB": report.get("peakGB"),
            "empty": [name for name, row in rows.items() if not natural.normalize(row["text"])],
            "groups": groups,
        }
    natural.write(args.output, summary)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work", type=Path, required=True, help="folder holding the prepared clips")
    commands = parser.add_subparsers(required=True)
    command = commands.add_parser("prepare")
    command.set_defaults(action=prepare)
    command = commands.add_parser("run")
    command.add_argument("--model", type=Path, required=True, help="disposable local folder with the MLX weights")
    command.add_argument("--options", type=json.loads, default={}, help="JSON arguments for the model's generate")
    command.add_argument("--output", type=Path, required=True)
    command.set_defaults(action=run)
    command = commands.add_parser("score")
    command.add_argument("--baseline", type=Path, required=True)
    command.add_argument("--output", type=Path, required=True)
    command.add_argument("candidates", type=Path, nargs="+")
    command.set_defaults(action=score)
    args = parser.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")
    args.action(args)


if __name__ == "__main__":
    main()
