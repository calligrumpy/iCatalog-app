# Searching 50 iCatalog previews with Immich’s SigLIP 2 model

**The intended photo ranked first for 49 of 50 subject names and 47 of
50 phrases that avoided those names.** Both runs returned identical top
three results, target ranks and scores at six decimal places for all
[120 queries](siglip2-results.tsv).

| Queries | First | Top 3 | Top 5 |
|---|---:|---:|---:|
| Original English subject names | 49/50 | 50/50 | 50/50 |
| English descriptions of those subjects | 47/50 | 49/50 | 50/50 |
| French, German, Spanish and Japanese spot checks | 10/10 | 10/10 | 10/10 |

## What changed compared with caption search

The [saved SmolVLM captions](description-comparison.md#smolvlm-captions-from-19-december)
contained 42 of the 50 intended terms, with three additional substring
matches. SigLIP 2 ranked all eight missed targets first for their names
(astronaut, clock, volcano, iceberg, rainbow, castle, airplane and umbrella).
For example, the astronaut caption described a woman in a space suit.
Both “astronaut” and “woman in a space suit” found her first with SigLIP 2.

The two methods answer different questions. Literal search can return
nothing or several unranked matches. A similarity ranking always has a
first result when the catalogue contains images. An image can also be a
reasonable answer without being the preselected target.

| English query where another image ranked first | Intended image | Rank | First result |
|---|---|---:|---|
| mountain | mountain lake | 2 | volcano |
| building with rotating sails | windmill | 2 | skyscraper |
| musical instrument with black and white keys | piano | 2 | violin |
| tower that guides ships | lighthouse | 4 | pagoda |

**Ten searches for absent subjects** illustrate why the highest score
alone cannot confirm a match. “Strawberry” ranked the apple first
(0.073969), above the score of the correct clock for “clock” (0.069561).
No single minimum cosine score could reject all ten and retain every
correct first result. A larger test should include near neighbours and
absent subjects before choosing how to display weak matches.

## Search sensitivity

The [D241 search controls](development.md#semantic-search) use the
following inclusive minimum scores. These counts use the saved study
scores. A target counts if its score meets the minimum. An absent query
counts as rejected if even its highest score falls below the minimum.

| Minimum | Intended targets retained (110) | Absent queries rejected (10) |
|---|---:|---:|
| Broad 0.050 | 110 | 3 |
| 0.060 | 110 | 7 |
| 0.070 | 108 | 7 |
| Balanced 0.075 | 108 | 10 |
| Strict 0.090 | 102 | 10 |

The integrated replay with the SQLite index also retained 108 targets at
Balanced and rejected all ten original absent queries. It filtered out
the clock for “clock” and the bicycle for “自転車”. The original ranking
remains available with `--min-similarity -1`. The 120 queries helped
choose the minimum, so the results describe calibration on this collection.

Seven additional queries used the same images with the Balanced default.
“Birds” returned the flamingo, eagle and owl. “Musical instruments” returned
the violin, guitar and piano. “Wild animals” returned seven images including
the zebra, giraffe and elephant. “Toaster” and “cheetah” gave no visual
results. Two queries still produced misleading hits. “Kangaroo” returned
the giraffe (0.077490) and “traffic light” returned the bicycle (0.082739).
These cases motivate testing [adaptive thresholds](decisions.md#d242--evaluate-adaptive-thresholds-later-2026-12-27)
on independent, larger collections.

## CPU measurements

| Stage | Run 1 | Run 2 |
|---|---:|---:|
| Load visual model | 0.289 s | 0.288 s |
| Decode, resize and encode 50 previews | 6.729 s | 6.569 s |
| Load text model and tokenizer | 1.356 s | 1.309 s |
| Run 120 queries | 4.873 s | 4.903 s |
| Median query, including ranking | 40.50 ms | 40.75 ms |
| 95th percentile query | 40.99 ms | 41.34 ms |
| Total timed work | 13.248 s | 13.070 s |
| Peak resident memory | 2.99 GiB | 3.03 GiB |

Both runs started a fresh process with local model files. The OS could
cache reads. Timings start after loading and verifying the JPEG bytes.
Both models stayed resident. Peak RSS covers the whole process as measured
by macOS `/usr/bin/time -l`. The benchmark held the image vectors in memory.
A query includes tokenisation, text encoding and sorting all 50 scores.
Import, preview generation, model downloads and a persistent index are
outside these timings. The caption benchmark includes database writes.

## How the test worked

On 27 December 2026 an isolated Rust benchmark ran the
[Immich SigLIP 2 export](https://huggingface.co/immich-app/ViT-B-16-SigLIP2__webli/tree/5f3fc29104ebcf51e9d893af57604badd51a3ea6)
on an Apple M1 Max with 64 GB of unified memory. The export is the model
listed in [Immich's default configuration](https://docs.immich.app/install/config-file/).
The test used both ONNX graphs and the tokenizer from that revision.
It did not run the Immich server, train a model or add search to iCatalog.

1. Use the release CLI at `fa853d4` to import the
   [50 public-domain images](description-samples.md) into a disposable
   catalogue and generate embedded previews. Import reported one EXIF error
   for the volcano. All 50 previews were generated. Match each source SHA-256
   against the existing sample manifest, then verify the JPEG against its
   preview hash. Pass only the JPEG pixels to the image encoder.
2. Decode the oriented JPEG and resize the full frame to 224 × 224 with
   Catmull–Rom bicubic interpolation in Rust `image` 0.25.10. Use RGB
   channels first, scaled to [−1, 1]. Resampling may differ slightly
   from Immich's Pillow implementation.
3. Encode lowercase, punctuation-free queries directly with `tokenizers`
   0.23.2, including the end token and right padding to 64 tokens.
   Use one example per call, `ort` 2.0.0-rc.12 on CPU with four intra-op
   threads, and no prompt, filenames, metadata or captions.
4. Normalise each 768-component vector to unit length, then sort all
   50 images by descending dot product. Count the rank of one preselected
   target. The top three include the first result. Other relevant images
   were not labelled. Raw image vectors take 153,600 bytes in total at
   32 bits per component, excluding index and database overhead.

The phrases were chosen with knowledge of the photos and existing captions
before inspecting any SigLIP 2 rankings. Each omits the original search
word. The multilingual and absent-subject searches are small spot checks.
The same images recur across groups, often with only one clear example of
a subject. These results cannot establish accuracy or latency for large
libraries with similar photographs.

## Integrated replay (D239)

The subsequent [iCatalog search integration](development.md#semantic-search)
repeated all 120 queries with numeric filenames after removing the copies
of the originals. All 110 intended ranks matched the study. The first
result was unchanged on all 120 queries, including the ten absent subjects.
The engine reused all 50 vectors on a second indexing pass.

Three lower rankings differed. For “train”, bridge and bicycle exchanged
second and third place. For “floating arch of ice”, canyon replaced mountain
in third. For “black and white striped animal”, cat and violin exchanged
second and third. Changing only the standalone benchmark's JPEG decoder
from `zune-jpeg` 0.5.19 to the workspace's 0.5.15 reproduced all three
differences. The original TSV and timings above describe the standalone run.
