"""Compare bounded PSO retention policies on one native pipeline usage capture.

The capture records cumulative counters per window, not individual binds: replay one
request per active key/window ordered by its last bind, with its active-frame delta
as the frequency. Start all models empty and compare *repeat* misses. Sizes are
driver blob bytes; timings are sampled driver reloads, not measured frame stalls.
"""
import argparse
import csv
import heapq
import itertools


class Cache:
    def __init__(self, policy, budget):
        self.policy = policy
        self.budget = budget
        self.used = 0
        self.peak = 0
        self.clock = 0
        self.age = 0
        self.resident = {}
        self.victims = []

    def access(self, key, size, cost, frames):
        previous = self.resident.pop(key, None)
        frequency = frames
        if previous is not None:
            _, old_size, old_frequency = previous
            self.used -= old_size
            frequency += old_frequency
        if size > self.budget:
            return False
        self.clock += 1
        # GreedyDual-Size-Frequency. The most recent eviction ages all older entries.
        score = self.clock if self.policy == "lru" else self.age + frequency * cost / size
        self.resident[key] = (self.clock, size, frequency)
        self.used += size
        heapq.heappush(self.victims, (score, self.clock, key))
        while self.used > self.budget:
            victim_score, generation, victim = heapq.heappop(self.victims)
            entry = self.resident.get(victim)
            if entry is None or entry[0] != generation:
                continue
            self.age = victim_score
            self.used -= entry[1]
            del self.resident[victim]
        # Bound the replay's stale priority records as well as the modeled resident set.
        if len(self.victims) > 2 * len(self.resident) + 32:
            self.victims = [(s, g, k) for s, g, k in self.victims
                            if k in self.resident and self.resident[k][0] == g]
            heapq.heapify(self.victims)
        self.peak = max(self.peak, self.used)
        return previous is not None


def requests(path):
    previous_frames = {}
    with open(path, newline="", encoding="utf-8-sig") as source:
        reader = csv.DictReader(source, delimiter="\t")
        for _, rows in itertools.groupby(reader, key=lambda row: row["sample_frame"]):
            batch = []
            for row in rows:
                key = row["native_key"]
                frames = int(row["active_frames"])
                delta = frames - previous_frames.get(key, 0)
                previous_frames[key] = frames
                if delta <= 0:
                    continue
                loads = int(row["cached_loads"])
                cost = int(row["cached_load_us_total"]) / loads if loads else None
                batch.append((int(row["last_used_frame"]), key, int(row["cached_blob_bytes"]), cost, delta))
            for _, key, size, cost, delta in sorted(batch):
                yield key, size, cost, delta


def compare(trace, budgets):
    known = [(key, size, cost, delta) for key, size, cost, delta in trace if size > 0]
    keys = {key for key, *_ in known}
    print(f"{len(keys)} sized pipelines, {len(known)} sampled requests; {len(trace)-len(known)} unsized requests omitted.")
    print("policy  budget_MiB  peak_blob_MiB  repeat_misses  repeat_50ms_plus  repeat_unknown_cost  repeat_driver_work_s")
    for policy, budget in [("unbounded", float("inf"))] + [(p, b) for b in budgets for p in ("lru", "cost")]:
        cache = Cache(policy, budget * 2**20)
        seen = set()
        repeat = slow = unknown = 0
        work_us = 0.0
        for key, size, cost, frames in known:
            # One millisecond for ranking an unmeasured PSO; exclude it from reported cost.
            hit = cache.access(key, size, 1000 if cost is None else max(cost, 1), frames)
            if key in seen and not hit:
                repeat += 1
                if cost is None:
                    unknown += 1
                else:
                    slow += int(cost >= 50_000)
                    work_us += cost
            seen.add(key)
        print(f"{policy:9} {budget:10g} {cache.peak/2**20:14.1f} {repeat:14} {slow:17} {unknown:20} {work_us/1e6:20.1f}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace")
    parser.add_argument("--mib", nargs="+", type=int, default=[128, 256, 512], help="budgets in cached blob MiB")
    args = parser.parse_args()
    if any(b <= 0 for b in args.mib):
        parser.error("budgets must be positive")
    compare(list(requests(args.trace)), args.mib)
