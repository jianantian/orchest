"""Check paired results and summarize raw Orchest/llama.cpp logs. Python 3.11+."""
import argparse
import csv
import json
from pathlib import Path
from statistics import mean, median


def exact_object(obj, expected):
    return (isinstance(obj, dict) and obj.keys() == expected.keys()
            and all(type(obj[k]) is type(v) and obj[k] == v for k, v in expected.items()))


def extract(row):
    """Audit strict scoring and report format-only failures separately."""
    assert row["dry"] is False and row["ms"] > 0
    calls = row["calls"]
    assert calls, "missing inference data"
    for call in calls:
        assert call["in"] > 0 and call["out"] > 0 and call["cache"] == 0
    answers = [c for c in calls if not c["summary"]]
    assert len(answers) <= 1
    raw = answers[0]["answer"].strip() if answers else ""
    exact = False
    try:
        exact = exact_object(json.loads(raw), row["expected"])
    except ValueError:
        pass
    assert row["pass"] == (row["status"] == "ok" and exact)
    unfenced = raw
    if raw.startswith("```") and raw.endswith("```"):
        unfenced = raw[3:-3].removeprefix("json").strip()
    try:
        obj = json.loads(unfenced)
    except ValueError:
        obj = None
    correct = sum(
        type(obj.get(k)) is type(v) and obj.get(k) == v
        for k, v in row["expected"].items()
    ) if isinstance(obj, dict) else 0
    facts = ["old", "new"] if row["case"] == "code" else ["day", "time", "room"]
    facts_ok = isinstance(obj, dict) and all(obj.get(k) == row["expected"][k] for k in facts)
    return {
        "facts_ok": facts_ok, "answered": bool(answers) and row["status"] == "ok",
        "i": row["i"], "case": row["case"], "regime": row["regime"],
        "managed": row["managed"], "position": row["pos"],
        "pass": row["pass"], "unfenced_pass": row["status"] == "ok" and exact_object(obj, row["expected"]),
        "correct_fields": correct, "fields": len(row["expected"]),
        "summaries": len(calls) - len(answers), "calls": len(calls),
        "input": sum(c["in"] for c in calls), "output": sum(c["out"] for c in calls),
        "summary_input": sum(c["in"] for c in calls if c["summary"]),
        "summary_output": sum(c["out"] for c in calls if c["summary"]),
        "elapsed_s": row["ms"] / 1000, "prefill_s": sum(c["prompt_ms"] for c in calls) / 1000,
        "decode_s": sum(c["decode_ms"] for c in calls) / 1000,
        "receipts": sum(c["receipts"] for c in answers),
        "status": row["status"], "answer": raw,
    }


def paired(rows, cap_probe=False):
    groups = {}
    for r in rows:
        key = r["regime"], r["case"], r["i"]
        g = groups.setdefault(key, {})
        assert r["managed"] not in g
        g[r["managed"]] = r
    expected = {(regime, case, i)
                for i in range(4)
                for regime in ("tight", "wide", "control")
                for case in ("calendar", "code")
                if regime != "control" or case == ("calendar" if i % 2 else "code")}
    if cap_probe:
        expected = {("tight","code",0), ("tight","calendar",0)}
    assert groups.keys() == expected
    for key, g in sorted(groups.items()):
        a, b = g[False], g[True]
        window = (2406 if cap_probe else 2150) if key[0] == "tight" else 10000
        assert a["expected"] == b["expected"] and a["window"] == b["window"] == window
        assert {a["pos"], b["pos"]} == {0, 1}
        if key[0] == "control":
            assert a["calls"][0]["prompt_hash"] == b["calls"][0]["prompt_hash"]
        yield extract(a), extract(b)


def aggregate(pairs):
    def arm(rows):
        total = lambda k: sum(x[k] for x in rows)
        return {
            "pass": total("pass"), "unfenced_pass": total("unfenced_pass"),
            "answered": total("answered"), "facts_ok": total("facts_ok"),
            "correct_fields": total("correct_fields"), "fields": total("fields"),
            "calls": total("calls"), "summaries": total("summaries"),
            "input": total("input"), "output": total("output"),
            "summary_input": total("summary_input"), "summary_output": total("summary_output"),
            "mean_input": round(mean(r["input"] for r in rows), 2),
            "mean_output": round(mean(r["output"] for r in rows), 2),
            "median_s": round(median(r["elapsed_s"] for r in rows), 4),
            "mean_s": round(mean(r["elapsed_s"] for r in rows), 4),
            "mean_prefill_s": round(mean(r["prefill_s"] for r in rows), 4),
            "mean_decode_s": round(mean(r["decode_s"] for r in rows), 4),
        }
    old, new = map(arm, zip(*pairs))
    wins = sum(b["pass"] and not a["pass"] for a, b in pairs)
    losses = sum(a["pass"] and not b["pass"] for a, b in pairs)
    return {
        "n": len(pairs), "old": old, "new": new, "wins": wins, "losses": losses,
        "faster": sum(b["elapsed_s"] < a["elapsed_s"] for a, b in pairs),
        "median_paired_saving_pct": round(100 * median(
            1 - b["elapsed_s"] / a["elapsed_s"] for a, b in pairs), 2),
        "input_saving_pct": round(100 * (1 - new["input"] / old["input"]), 2),
        "token_saving_pct": round(100 * (1 - (new["input"] + new["output"]) /
                                         (old["input"] + old["output"])), 2),
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("--cap-probe", action="store_true")
    args = parser.parse_args()
    path = args.directory
    raw = [json.loads(line) for line in (path / "results.jsonl").read_text().splitlines()]
    pairs = list(paired(raw, args.cap_probe))
    groups = {regime: [p for p in pairs if p[0]["regime"] == regime]
              for regime in ("control", "wide", "tight")}
    groups["repeated"] = groups["wide"] + groups["tight"]
    groups["all"] = pairs
    groups["both_answered"] = [p for p in groups["repeated"] if all(r["answered"] for r in p)]
    for case in ("code", "calendar"):
        groups[case] = [p for p in groups["repeated"] if p[0]["case"] == case]
    for key in ["wide", "tight"]:
        for case in ["code", "calendar"]:
            groups[key + "_" + case] = [p for p in groups[key] if p[0]["case"] == case]
    summary = {key: aggregate(group) for key, group in groups.items() if group}
    (path / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    with (path / "trials.csv").open("w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=pairs[0][0].keys(), lineterminator="\n")
        writer.writeheader()
        for pair in pairs:
            writer.writerows(pair)
    for key, s in summary.items():
        old, new = s["old"], s["new"]
        print(key, s["n"], 'completion', old["pass"], new["pass"], 'tokens',
              old["mean_input"], new["mean_input"], 'seconds', old["median_s"],
              new["median_s"], 'paired saving %', s["median_paired_saving_pct"])


if __name__ == "__main__":
    main()
