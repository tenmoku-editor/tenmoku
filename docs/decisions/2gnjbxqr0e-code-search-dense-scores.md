# Code search: dense scores, common words, a cheap name boost (T528, Mac T2482)

The spec is `docs/specs/2gnjbxqr0e-codeindex-search-scores-into-dense-per.md`.
This records the measurement its C3 asks for, and the one change beyond the
spec's list that the measurement called for.

## Measurement

`cargo bench -p fe-nav --bench nav -- "code search"`, with two bench binaries
built from base (`33120c8`) and from this card's head. They ran alternately,
base then head, 3 rounds each, each round from its own `CRITERION_HOME`.
Machine: Linux, Intel Xeon E-2386G, 12 threads. Load average (1, 5, 15 min)
from 9.39 / 13.59 / 11.67 at the start (00:08) to 9.39 / 11.47 / 11.70 at the
end (00:17); it peaked at 17.20 at the start of head round 1. Other lanes were
running, so the means swing (base's 3-word mean went from 593 ms in round 1
to 235 ms in round 3); the fastest samples are steadier.

`scripts/bench-compare.sh base head` (fastest sample over the 3 rounds):

| base | head | change | case |
|---|---|---|---|
| 3.09 s | 1.86 s | -39.6% | code search 10k files/build default threads |
| 228.13 ms | 15.52 ms | -93.2% | code search 10k files/query 3 words |
| 229.04 ms | 4.33 ms | -98.1% | code search 10k files/query 8 words |
| 227.84 ms | 539.27 µs | -99.8% | code search 10k files/query rare identifier |

Each query case is at most 1/10 of base's fastest: 3 words at 6.8%, 8 words
at 1.9%, rare identifier at 0.24%. The build doesn't change in this card. Its
difference is noise from the load, as the build is measured first in each
round.

Hits, the same in every round:

| case | base | head |
|---|---|---|
| 3 words (`where do we update the frame`) | 50, first `local_0_0` matching update, frame | 50, the same first |
| rare identifier (`rare_needle_fn`) | 50, first `rare_needle_fn` | 6, first `rare_needle_fn` |
| 8 words | 50, first `local_1_1` matching buffer, update, display, cursor | 50, the same first |

The rare identifier's 44 lost hits are chunks found only by *fn*, a common
word. They are the hits the spec drops.

## The byte pre-check in the name boost

The first head build (spec items 1 to 5, boost decided once per name id and
only where it could enter the file's buffer and the global heap) measured
67 ms on the 3-word case against base's ~291 ms that day, about 23%. Phase
timing put scoring at 1.2 ms and selection at 52 ms, with about 230,000 found
chunks, every one decided. With the boost turned off for the probe, selection
fell to about 6.4 ms.

The 3-word query boosts nothing: no generated name holds *update* and
*frame*. So the bar the global heap sets never rises above an unboosted score,
and every chunk's boosted score could enter it. Every chunk name is
distinct, so the per-name cache doesn't help either.

So `name_matches` first rules out an ASCII name from its bytes, exactly. A
key can only be one of the name's words if the name has every byte of the
key. The one exception is a final *y*: folding can add one (`retries` gives
*retry*), so that byte isn't required. A key can only be the whole name if it
is as long as the name without underscores. A name that fails both is not
boosted. One that passes takes the full word walk as before. The cache by
name id is a dense `Vec`, grown on demand, instead of a hash map. This brought
the 3-word case to about 15.5 ms.

## Expected on the Mac

The spec expects, on a quiet M3 Max, about 5 to 15 ms for 3 words, under 5 ms
for the rare identifier, and under 15 ms for 8 words. This Xeon, under load,
gives 15.5, 0.54 and 4.3 ms. Card 3 (Mac T2484) measures again and sets the
budgets.
