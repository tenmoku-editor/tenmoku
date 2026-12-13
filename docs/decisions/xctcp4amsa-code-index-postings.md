# Code index: delta-encoded postings, trimmed at finish (T531, Mac T2483)

The spec is `docs/specs/xctcp4amsa-codeindex-stores-each-word-s-postings-as.md`.
This records the measurement its C2 and C3 ask for, and the two speed
changes beyond the spec's list that the first measurement called for.

## Measurement

`cargo bench -p fe-nav --bench nav -- "code search"`, with two bench binaries
built from base (`0641eab`) and from this card's head (`749b17b`). They ran
alternately, base then head, 3 rounds each, each round from its own
`CRITERION_HOME`. Machine: Linux, Intel Xeon E-2386G, 12 threads. Load
average (1, 5, 15 min) 3.05 / 2.31 / 2.44 at the start (03:28) and
3.18 / 3.20 / 2.83 at the end (03:33).

### Stats lines

Base, all three rounds:

```
code index: 10000 files, 300001 chunks, 270479 terms, 6578859 postings, approx_bytes 157468678 (157.5 MB), capped false; peak RSS 94 MB -> 190 MB (+96 MB)
code index: 10000 files, 300001 chunks, 270479 terms, 6578859 postings, approx_bytes 157468678 (157.5 MB), capped false; peak RSS 93 MB -> 191 MB (+98 MB)
code index: 10000 files, 300001 chunks, 270479 terms, 6578859 postings, approx_bytes 157468678 (157.5 MB), capped false; peak RSS 93 MB -> 189 MB (+97 MB)
```

Head, all three rounds:

```
code index: 10000 files, 300001 chunks, 270479 terms, 6578859 postings, approx_bytes 75802482 (75.8 MB), capped false; peak RSS 92 MB -> 146 MB (+53 MB)
code index: 10000 files, 300001 chunks, 270479 terms, 6578859 postings, approx_bytes 75802902 (75.8 MB), capped false; peak RSS 93 MB -> 144 MB (+52 MB)
code index: 10000 files, 300001 chunks, 270479 terms, 6578859 postings, approx_bytes 75803467 (75.8 MB), capped false; peak RSS 92 MB -> 143 MB (+51 MB)
```

Files, chunks, terms and postings are base's. `approx_bytes` is 75.8 MB,
under the 80 MB the spec allows, 48% of base's. It differs by a few hundred
bytes between rounds: the build's worker threads hand over batches in a
different order each time, so the chunk ids differ, and with them some
gaps' varint lengths. The peak RSS grows by 51 to 53 MB, against 96 to 98.
The 75.8 MB includes 2.2 MB of name shapes (below); the postings alone
came to 73.6 MB.

### Speed

`scripts/bench-compare.sh base head` (fastest sample over the 3 rounds):

| base | head | change | case |
|---|---|---|---|
| 1.58 s | 1.60 s | +0.8% | code search 10k files/build default threads |
| 14.75 ms | 6.85 ms | -53.6% | code search 10k files/query 3 words |
| 3.69 ms | 3.12 ms | -15.5% | code search 10k files/query 8 words |
| 452.20 µs | 193.62 µs | -57.2% | code search 10k files/query rare identifier |

No case is more than 15% slower than base (exit 0).

Hits, the same in every round, on both sides:

| case | hits | first |
|---|---|---|
| 3 words (`where do we update the frame`) | 50 | `local_0_0`, matching update, frame |
| rare identifier (`rare_needle_fn`) | 6 | `rare_needle_fn`, matching rare_needle_fn, rare, needle, fn |
| 8 words | 50 | `local_1_1`, matching buffer, update, display, cursor |

## What the spec's items alone gave

The first head build had only the spec's items (`PostingList`, the trim at
`finish`, and the carried T528 F1 fix). Its memory was as above (73.6 MB),
but an A/B of 3 alternating rounds (02:53 to 02:59, load about 3 to 4) gave:

| base | head | change | case |
|---|---|---|---|
| 1.58 s | 1.58 s | -0.2% | build default threads |
| 14.68 ms | 20.59 ms | +40.3% | query 3 words |
| 3.71 ms | 4.43 ms | +19.5% | query 8 words |
| 444.83 µs | 825.64 µs | +85.6% | query rare identifier |

A probe (since removed) timed `search`'s phases on both sides, the head
with the spec's items and the decoding fast path described below:

| case | base: score / select | head: score / select |
|---|---|---|
| 3 words | 1.2 ms / 13.7 ms | 1.7 ms / 19.0 ms |
| rare identifier | 0.30 ms / 0.16 ms | 0.45 ms / 0.13 ms |
| 8 words | 1.1 ms / 2.6 ms | 1.5 ms / 2.7 ms |

Three things came out of it:

- **The 3-word query's selection** didn't change in code but got 5 ms
  slower. In it, the name boost decides about 230,000 names, reading each
  name's `Arc<str>` for T528's byte pre-check. With that read skipped
  (probe only) selection took 5.2 ms. So it's a cache miss per name, and
  the names, allocated among the posting lists, sit worse in memory now
  that those lists' allocation sizes changed. Turning the trim off didn't
  change it, nor did putting back `str::to_lowercase`.
- **Decoding** made scoring about 0.4 ms slower per 230,000 postings. A
  fast path for the common posting (a one-byte gap and a one-byte
  frequency, decoded together) took the rare identifier from 828 to
  592 µs. A batched decoder (four postings per 8-byte word through a
  closure) made scoring slower instead (3-word 1.7 → 3.4 ms) and was
  dropped.
- **The rare identifier** spends its scoring on *fn*, a common word in
  270,000 chunks, whose postings were all decoded to add to the 6 chunks
  the other words found.

## The two changes beyond the spec

- **Name shapes.** `CodeIndex` keeps one `u64` per name id: the classes
  of the name's lowercased bytes (a bit each for a-z and 0-9, 12 shared
  by the rest) and its length without underscores, up to 255. The
  pre-check reads it instead of the name. It's T528's check, with bytes
  folded into classes, so it can let more names through to the full walk
  but never fewer, and no boost changes. It costs 8 bytes a name, about
  2.2 MB, counted in `approx_bytes`. Selection on the 3-word query went to
  about 5.2 to 5.6 ms.
- **A common word skips to the chunks found.** While the chunks the other
  words find are at most a 64th of the shortest common word's list, their
  ids are kept, sorted, and each common list seeks to each in turn
  (`postings::Iter::seek`), stepping over four one-byte postings at once
  by summing their gaps with one multiply. Scores are summed in the same
  order as before. The rare identifier's scoring went to about 0.14 to
  0.18 ms.

## Expected on the Mac

The Mac's allocator places the names differently, so the spec-only
slowdown in the 3-word selection may not have shown there; the shapes take
the name reads out of that loop either way. Card 3 (Mac T2484) measures
again and sets the budgets.
