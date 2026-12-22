# split.py FRAMES_TSV : medians over the measured window of pass building, wire and their sum.
import csv, statistics, sys
rows = list(csv.DictReader(open(sys.argv[1]), delimiter="\t"))
def col(name): return [float(r[name]) for r in rows if r.get(name)]
b, w = col("pass building"), col("wire and hand-off")
s = [float(r["pass building"]) + float(r["wire and hand-off"]) for r in rows if r.get("pass building") and r.get("wire and hand-off")]
q = lambda xs, p: sorted(xs)[min(len(xs) - 1, int(p * len(xs)))]
print(f"frames={len(rows)} building median={statistics.median(b):.2f} wire median={statistics.median(w):.2f} "
      f"building+wire median={statistics.median(s):.2f} p99={q(s,0.99):.2f} whole frame median={statistics.median(col('whole frame')):.2f} gpu median={statistics.median(col('GPU time')):.2f}")
