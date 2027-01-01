"""UTC cohorts from committed local windows. Never combine different evidence sources."""
from datetime import datetime, timezone
from decimal import Decimal
import os
from pathlib import Path
import tempfile

import feedback_motif as motif
from feedback_report import require
from feedback_store import aggregate, encode

DAY = 86400
RULE = 1
FILES = ("daily.json", "daily.md")


def ratio(numerator, denominator):
    # Keep exact components even when the fraction has no finite decimal expansion.
    return [numerator, denominator] if denominator else None


def measures(row, basis):
    c = row["totals"]
    if not c or basis == "observations":
        return {}
    if basis == "receipts":
        return dict(registration=ratio(c["registered"], c["requests"]),
                    delivery=ratio(c["delivered"], c["registered"]))
    if basis == "sdk":
        return dict(matched=ratio(c["matched"], c["registered"]),
                    retries_per_run=ratio(c["model_retries"], c["started"]))
    eligible = c["tasks"] - c["skipped"]
    final = c["accepted"] + c["rejected"] + c["partial"]
    bills = row["billing"] or {}
    covered = sum(b["covered"] for b in bills.values())
    unit = None
    if len(bills) == 1 and covered == final == eligible and c["accepted"]:
        currency, amount = next(iter(bills.items()))
        unit = dict(currency=currency, micros_per_accepted=ratio(amount["micros"], c["accepted"]))
    return dict(first_pass=ratio(c["first_pass"], c["first_assessed"]),
                first_coverage=ratio(c["first_assessed"], eligible),
                final_pass=ratio(c["accepted"], final), final_coverage=ratio(final, eligible),
                billing_coverage=ratio(covered, eligible), unbilled=eligible-covered,
                cost_per_accepted=unit)


def motif_measures(counts):
    results = {}
    for entry in motif.ENTRIES:
        c = {k: counts[f"{entry}.{k}"] for k in motif.FIELDS}
        parsed = c["first_accepted"] + c["first_rejected"]
        results[entry] = dict(first_parse=ratio(c["first_accepted"], parsed),
                              parse_coverage=ratio(parsed, c["finished"]),
                              usage_coverage=ratio(c["bill_known"], c["finished"]),
                              known_micro_usd=c["micro_usd"] if c["bill_known"] else None)
    return results


def days(history, grant, now):
    """A window ending exactly at midnight belongs to the day that just ended."""
    meta = grant["profile"]
    p = meta["period"]
    through = now // p * p
    retained = max(grant["since"], through - p * grant["history"])
    result = []
    for start in range(retained // DAY * DAY, now + 1, DAY):
        boundary = start // p * p
        authorized = max(grant["since"], boundary)
        left = max(retained, authorized)
        right = min(through, (start + DAY) // p * p)
        if right <= left:
            continue
        row = aggregate(history, meta, left, right)
        expired = (left - authorized) // p
        row["expected"] += expired
        if expired:
            row["status"] = "partial"
            row["review"].append("retention_gap")
        known, late, updated = history.execute("""
            SELECT count(first_seen), count(CASE WHEN first_seen >= end + ? THEN 1 END), max(updated)
              FROM windows LEFT JOIN arrivals USING(end)
             WHERE end>? AND end<=? AND conflict=0""", (p, left, right)).fetchone()
        row.update(date=datetime.fromtimestamp(start, timezone.utc).date().isoformat(),
                   closed=now >= start + DAY, partial_start=authorized > boundary,
                   expired=expired, late=late, timing_unknown=row["valid"]-known, updated=updated,
                   coverage=ratio(row["valid"], row["expected"]), measures=measures(row, meta["basis"]))
        if meta["basis"] == "observations" and meta["product"] == "motif" and row["totals"]:
            row["measures"] = motif_measures(row["totals"])
        if meta["basis"] == "tasks" and row["totals"]:
            if row["measures"]["unbilled"]:
                row["review"].append("incomplete_billing")
            if row["totals"]["write_conflicts"]:
                row["review"].append("write_conflict")
        result.append(row)
    return result


def compare(before, after):
    """Side by side only. Product mix, model and account scope are not in the packets."""
    left, a = before
    right, b = after
    require(left["basis"] != "observations")
    require(all(left[k] == right[k] for k in left if k not in ("sdk", "host")))
    require(all(d["closed"] and not d["partial_start"] and not d["expired"] for d in (a, b)))
    warnings = ["model_and_population_unverified"]
    if left["host"] != right["host"]:
        warnings.append("host_changed")
    if a["status"] != "complete" or b["status"] != "complete":
        warnings.append("incomplete_windows")
    if a["expected"] != b["expected"]:
        warnings.append("window_count_changed")
    unit = {"receipts": "requests", "sdk": "started", "tasks": "tasks"}[left["basis"]]
    if a["totals"].get(unit) != b["totals"].get(unit):
        warnings.append("volume_changed")
    if a["valid"] == a["idle"] or b["valid"] == b["idle"]:
        warnings.append("no_observed_work")
    if left["basis"] == "tasks":
        if set(a["billing"] or {}) != set(b["billing"] or {}):
            warnings.append("currency_set_changed")
        for key in ("first_coverage", "final_coverage", "billing_coverage"):
            rates = [d["measures"].get(key) for d in (a, b)]
            if any(not r or r[0] != r[1] for r in rates):
                warnings.append("incomplete_" + key)
    return dict(rule=RULE, warnings=warnings, before=dict(profile=left, day=a),
                after=dict(profile=right, day=b))


def fraction(pair):
    return f"{pair[0]}/{pair[1]}" if pair else "未知"


def rate(pair):
    return f"{fraction(pair)} ({pair[0] / pair[1]:.1%})" if pair else "未知"


def money(bill):
    if not bill:
        return "未知"
    micros, deliveries = bill["micros_per_accepted"]
    value = Decimal(micros) / (deliveries * 1_000_000)
    return f"{value:.6g} {bill['currency']}"


def motif_brief(counts, measures):
    for entry in motif.ENTRIES:
        c = {k: counts[f"{entry}.{k}"] for k in motif.FIELDS}
        m = measures[entry]
        yield (f"### {entry} · 新增请求 {c['requests']} · 结束请求 {c['finished']} · "
               f"根运行 {sum(c[k] for k in motif.RUNS)} · brief 调用 {c['brief_calls']} · 重试 {c['model_retries']}")
        if not c["finished"]:
            continue
        roots = [f"{k[5:]} {c[k]}" for k in motif.RESULTS if c[k]]
        if roots:
            yield "根结果 " + "、".join(roots)
        yield (f"首稿解析通过 {rate(m['first_parse'])} · 解析判定覆盖 {rate(m['parse_coverage'])} · "
               f"未判定 {c['first_unassessed']} · 首稿失败 {c['first_failed']}")
        yield (f"保留原稿 {c['final_original']} · 新稿 {c['final_new']} · 局部编辑 {c['final_edit']} · "
               f"对话 {c['final_conversation']} · 拒绝 {c['final_rejected']} · 失败 {c['final_failed']} · "
               f"含降级 {c['degraded']}")
        yield (f"终态入队 {c['sse_queued']} · 接收端关闭 {c['sse_closed']} · 未尝试 {c['sse_not_attempted']}")
        amount = m["known_micro_usd"]
        cost = "未知" if amount is None else f"{Decimal(amount) / 1_000_000} USD"
        yield (f"已知模型用量费用 {cost} · 覆盖 {rate(m['usage_coverage'])} · 缺费 {c['bill_unknown']}")


def brief(report):
    m = report["profile"]
    sdk, host = (".".join(map(str, m[key])) for key in ("sdk", "host"))
    yield f"# {m['product']} / {m['entry']} · {m['basis']} · UTC"
    generated = datetime.fromtimestamp(report["generated"], timezone.utc).isoformat()
    yield (f"{m['environment']} / {m['samples']} · SDK {sdk} · 宿主 {host} · 验收 {m['policy']} · "
           f"规则 {RULE} · 生成时间 {generated} · 来源 {report['source']} · 授权期淘汰 {report['dropped']}")
    if m["basis"] == "observations":
        yield "按 UTC 采样周期归档相邻快照的事件变化。空窗表示计数无变化。"
        if m["product"] == "motif":
            yield "判定和用量按请求结束时计入。终态入队后是否送达、用户是否采用及实际结算金额未知。"
        else:
            yield "首次合格率和费用未知。"
    if not report["days"]:
        yield "尚无应收完整窗口。"
    for d in reversed(report["days"]):
        label = "已结束" if d["closed"] else "进行中"
        if d["partial_start"]:
            label += "，首日仅含授权后窗口"
        yield f"## {d['date']}（{label}）"
        yield (f"窗口 {rate(d['coverage'])} · 空窗 {d['idle']} · 缺报 {d['missing']} · "
               f"冲突 {d['conflicts']} · 已过保留期 {d['expired']} · 迟到 {d['late']} · "
               f"到达时间未知 {d['timing_unknown']} · 修订 {d['revised']}")
        c, rates = d["totals"], d["measures"]
        if not c:
            yield "未收到有效窗口，业务量未知。"
        elif m["basis"] == "receipts":
            yield (f"登记 {rate(rates['registration'])} · 送达 {rate(rates['delivery'])} · "
                   f"回复 {c['replied']} · 完成 {c['completed']} · 失败 {c['failed']} · "
                   f"取消 {c['cancelled']} · 在途 {c['running']} · 未知 {c['unknown']}")
        elif m["basis"] == "sdk":
            yield (f"运行 {c['started']} · 登记匹配 {rate(rates['matched'])} · "
                   f"重试/运行 {fraction(rates['retries_per_run'])} · 压缩 {c['compactions']} · "
                   f"截断后接纳 {c['accepted_truncation']} · 事件缺口 {c['runs_with_gap']}")
            roots = [f"{k[5:]} {v}" for k, v in sorted(c.items()) if k.startswith("root_")]
            yield "根结果 " + "、".join(roots) if c["started"] else "无运行"
        elif m["basis"] == "observations" and m["product"] == "motif":
            yield from motif_brief(c, rates)
        elif m["basis"] == "observations":
            yield (f"请求 {c['requests']} · 跳过 {c['skipped']} · 前置条件失败 {c['precondition_failed']} · "
                   f"中断 {c['interrupted_unknown']} · 启动前失败 {c['pre_start_failed']} · 模型失败 {c['model_failed']}")
            yield (f"完整校验通过 {c['full_pass']} · 部分采纳 {c['partial_accept']} · 来源拒绝 {c['source_rejected']} · "
                   f"完整保存 {c['saved_full']} · 部分保存 {c['saved_partial']} · "
                   f"写冲突 {c['write_conflicts']} · 保存失败 {c['save_failed']}")
            yield (f"组织器运行 {c['runs']} · 模型重试 {c['model_retries']} · 事件缺口 {c['runs_with_gap']}")
        else:
            yield (f"已收任务 {c['tasks']} · 跳过 {c['skipped']} · 在途 {c['pending']} · "
                   f"部分采纳 {c['partial']} · 未判定 {c['unassessed']} · 写冲突 {c['write_conflicts']}")
            yield (f"首次合格 {rate(rates['first_pass'])}（判定覆盖 {rate(rates['first_coverage'])}）"
                   f" · 最终合格 {rate(rates['final_pass'])}（判定覆盖 {rate(rates['final_coverage'])}）")
            bill = rates["cost_per_accepted"]
            for currency, b in sorted((d["billing"] or {}).items()):
                yield f"已知费用 {Decimal(b['micros']) / 1_000_000} {currency}，覆盖 {b['covered']} 项"
            yield f"已收样本计费覆盖 {rate(rates['billing_coverage'])} · 每项合格交付费用 {money(bill)}"
        if d["review"]:
            yield "待核对 " + "、".join(d["review"])


def remove(root):
    for name in FILES:
        (root / name).unlink(missing_ok=True)


def publish(root, report):
    for name, body in zip(FILES, (encode(report), "\n\n".join(brief(report)) + "\n")):
        fd, tmp = tempfile.mkstemp(dir=root)
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as out:
                out.write(body)
            os.replace(tmp, root / name)
        finally:
            Path(tmp).unlink(missing_ok=True)
