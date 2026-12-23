"""End-to-end benchmark for `special_characters_filter` (native PyO3 vs Python fallback).

Run from the repository root after building the `mmops._pyo3` extension:

    nice -n 5 taskset -c <core> python benchmarks/special_characters_filter/e2e_bench.py

The script prints the resolved `mmops` package, the PyO3 callable, the Arrow
batch timings (3 interleaved rounds, median), and a real Daft dataframe
`select` timing (2 interleaved rounds, median).
"""

import os
import platform
import random
import statistics
import sys
import time

import pyarrow as pa

import mmops
import mmops.operators.text.special_characters as scmod
from mmops.operators.text import special_characters_filter

print("python =", sys.version.split()[0])
print("platform =", platform.platform(), platform.machine())
print("cpu_count =", os.cpu_count())
print("pyarrow =", pa.__version__)
print("mmops.__file__ =", mmops.__file__)
print("pyo3 =", mmops._pyo3)
native_callable = mmops._pyo3.special_characters_filter_arrow
print("native_callable =", native_callable)


def print_loadavg(label):
    try:
        with open("/proc/loadavg", encoding="utf-8") as handle:
            print(f"loadavg {label} =", handle.read().strip())
    except OSError:
        print(f"loadavg {label} = unavailable")


print_loadavg("before")

RNG = random.Random(20261222)
ASCII_POOL = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 _!~,.:;"
CJK_POOL = "中文测试物件编码解析流"
EMOJI_POOL = "😀🚀💡🔥🌍✨🧠💻"
SPECIAL_POOL = "!@#$%^&*()_+[]{}|;:',.<>?/\\~`"


def gen_texts(n, kind):
    out = []
    for i in range(n):
        if kind == "reference_gen":
            if i % 10 < 7:
                s = "".join(RNG.choice(ASCII_POOL) for _ in range(RNG.randint(80, 399)))
            else:
                s = "".join(
                    RNG.choice(ASCII_POOL + CJK_POOL + EMOJI_POOL + SPECIAL_POOL)
                    for _ in range(RNG.randint(40, 200))
                )
        elif kind == "pure_ascii":
            s = "".join(RNG.choice(ASCII_POOL) for _ in range(RNG.randint(80, 399)))
        elif kind == "mixed_cjk":
            s = "".join(
                RNG.choice(CJK_POOL + SPECIAL_POOL + "abcXYZ 0123")
                for _ in range(RNG.randint(60, 200))
            )
        elif kind == "emoji_mix":
            parts = []
            size = 0
            target = RNG.randint(170, 234)
            while size < target:
                r = RNG.random()
                if r < 0.40:
                    chunk = (
                        "".join(
                            RNG.choice("abcdefghijklmnopqrstuvwxyz")
                            for _ in range(RNG.randint(2, 7))
                        )
                        + " "
                    )
                elif r < 0.58:
                    chunk = RNG.choice(" .,!?'-")
                elif r < 0.86:
                    chunk = RNG.choice(CJK_POOL)
                else:
                    chunk = RNG.choice(EMOJI_POOL)
                parts.append(chunk)
                size += len(chunk.encode("utf-8"))
            s = "".join(parts)
        elif kind == "long_ascii":
            s = "".join(RNG.choice(ASCII_POOL) for _ in range(4096))
        elif kind == "long_mixed":
            s = "".join(RNG.choice(ASCII_POOL + CJK_POOL) for _ in range(2000))
        else:
            raise ValueError(kind)
        out.append(s)
    return out


WORKLOADS = {
    "reference_gen_50k": ("reference_gen", 50000),
    "pure_ascii_50k": ("pure_ascii", 50000),
    "mixed_cjk_50k": ("mixed_cjk", 50000),
    "emoji_mix_50k": ("emoji_mix", 50000),
    "long_ascii_2k": ("long_ascii", 2000),
    "long_mixed_2k": ("long_mixed", 2000),
}

original_pyo3 = scmod._pyo3


def call_native(arr):
    scmod._pyo3 = original_pyo3
    return special_characters_filter(arr, min_ratio=0.0, max_ratio=0.25)


def call_fallback(arr):
    scmod._pyo3 = None
    try:
        return special_characters_filter(arr, min_ratio=0.0, max_ratio=0.25)
    finally:
        scmod._pyo3 = original_pyo3


print("\n== Arrow batch operator (direct call, 3 interleaved rounds) ==")
print(
    f"{'workload':<22} {'MB':>7} {'native_s':>9} {'fallback_s':>10} "
    f"{'speedup':>8} {'match':>6}"
)
for name, (kind, n) in WORKLOADS.items():
    texts = gen_texts(n, kind)
    arr = pa.array(texts, type=pa.string())
    total_bytes = sum(len(s.encode("utf-8")) for s in texts)

    native_res = call_native(arr)
    fallback_res = call_fallback(arr)
    match = native_res.to_pylist() == fallback_res.to_pylist()

    native_times = []
    fallback_times = []
    for _ in range(3):
        t0 = time.perf_counter()
        call_native(arr)
        native_times.append(time.perf_counter() - t0)
        t0 = time.perf_counter()
        call_fallback(arr)
        fallback_times.append(time.perf_counter() - t0)
    nt = statistics.median(native_times)
    ft = statistics.median(fallback_times)
    print(
        f"{name:<22} {total_bytes / 1e6:7.2f} {nt:9.4f} {ft:10.4f} "
        f"{ft / nt:8.2f}x {str(match):>6}"
    )

print("\n== Real Daft dataframe select (reference_gen_50k, 2 interleaved rounds) ==")
try:
    import daft

    print("daft =", daft.__version__)
    kind, n = WORKLOADS["reference_gen_50k"]
    texts = gen_texts(n, kind)
    df = daft.from_pydict({"text": texts})

    def run_daft(native):
        if native:
            scmod._pyo3 = original_pyo3
        else:
            scmod._pyo3 = None
        try:
            t0 = time.perf_counter()
            out = df.select(
                special_characters_filter(df["text"]).alias("keep")
            ).to_pydict()["keep"]
            return time.perf_counter() - t0, out
        finally:
            scmod._pyo3 = original_pyo3

    _, out_native = run_daft(True)
    _, out_fallback = run_daft(False)
    print("daft match:", out_native == out_fallback)
    dt_n, dt_f = [], []
    for _ in range(2):
        t, _ = run_daft(True)
        dt_n.append(t)
        t, _ = run_daft(False)
        dt_f.append(t)
    print(
        f"daft_native_s={statistics.median(dt_n):.4f} "
        f"daft_fallback_s={statistics.median(dt_f):.4f} "
        f"speedup={statistics.median(dt_f) / statistics.median(dt_n):.2f}x"
    )
except Exception as exc:  # pragma: no cover - surfaced for diagnostics
    import traceback

    traceback.print_exc()
    print("DAFT_BENCH_ERROR:", repr(exc))

print_loadavg("after")
