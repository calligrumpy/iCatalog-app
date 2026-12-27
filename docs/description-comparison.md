# Local image description comparison

**SmolVLM-500M-Instruct found the most subjects among the three captioners**
on this Mac. It found
five more targets than BLIP Base and returned two fewer extra matches.
SmolVLM is now the default. For faster batches, choose BLIP Base. It
finished about 40 seconds sooner and used about 1.8 GiB less peak memory.

The [SigLIP 2 study](siglip2-study.md) uses the same images to test
ranking by visual similarity to a text query without generating captions.

## Results on 19 December 2026

These runs used the current v2 pipelines on the same 50 public images.
All three models generated 50 saved descriptions. Repeating each job found
50 current results and made no writes.

| Model | Intended hits | Other matches | Mean words | First saved | Total | After first | Peak RSS |
|---|---:|---:|---:|---:|---:|---:|---:|
| BLIP Base | 37/50 | 5 | 7.9 | 4.47 s | 49.84 s | 64.8/min | 2.25 GiB |
| Florence-2 Base FT | 32/50 | 7 | 15.6 | 4.07 s | 124.80 s | 24.4/min | 3.09 GiB |
| SmolVLM-500M-Instruct | 42/50 | 3 | 11.5 | 5.10 s | 89.73 s | 34.7/min | 4.06 GiB |

- **Search coverage.** SmolVLM gained camera, stars, church, skyscraper,
  pagoda, fountain, giraffe and sailboat over BLIP. SmolVLM missed three
  targets that BLIP found, including iceberg, rainbow and castle. All three
  models missed astronaut, clock and volcano.
- **Extra matches.** SmolVLM returned the volcano for “mountain”. A search
  for “cat” also returned the church and teapot because both descriptions
  contained “intricate”. The benchmark counts all other matches, even
  plausible ones.
- **Description quality.** SmolVLM named both the coffee and the saucer,
  and spotted the emblem on the chair. It called the blurred clock a sphere
  and placed the rocket at a construction site. Review specific claims such
  as the motorcycle model and the lettering on the helicopter. Check facts
  before reusing generated text.
- **Prompt compliance.** All 50 [saved SmolVLM captions](#smolvlm-captions-from-19-december)
  ended with a full stop and contained no second sentence. Some were short
  phrases such as “A guitar.” The application helped enforce the length
  and remove repeated openings.

### Choosing the SmolVLM prompt

We tried three instructions on the original nine images, then used the first
one for the 50-image run. The nine are part of the 50, so the full set is
not an independent evaluation. No prompt included a filename or search term.
All three retrieved seven of nine targets, missing “astronaut” and “clock”.

| Instruction | Mean words | Observation |
|---|---:|---|
| Describe the main subject, surroundings, colours and distinctive visible details in one concise sentence. Begin directly with the subject. Avoid speculation. | 14.8 | Mentioned the cat's green eyes and the photographer's tripod. |
| Write a short caption in one sentence. Name the main object first, then include its colour and setting. Only describe visible details. | 7.1 | Returned “Cat.” and “Mountain Lake.” |
| Describe this photograph in one sentence, including specific objects, colours and surroundings. | 28.2 | Described a stationary rocket as launching. The caption hit the token limit mid-sentence. |

These trials used the initial SmolVLM decoder. On all 50 images, 23 results
continued beyond the first sentence and five ended mid-thought. That run
found 42 targets with nine extra matches, averaged 25.5 words and took
120.64 seconds. The revised decoder looks for a full stop followed by a
space, with exceptions for initials and common abbreviations. It shortens
openings such as “The main subject is” and retains uncertainty by rewriting
“The main subject appears to be” as “Possibly”.

## Results on 17 December 2026

These results use the original v1 pipelines. The [v2 pipelines](development.md#local-image-descriptions)
remove common introductory phrases before saving, so new runs can produce
shorter captions and different search matches.

| Set | Model | Intended hits | Other matches | Mean words | First saved | Total | After first | Peak RSS |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| 50 | BLIP Base | 37/50 | 5 | 7.9 | 4.52 s | 55.17 s | 58.0/min | 2.26 GiB |
| 50 | Florence-2 Base FT | 32/50 | 7 | 21.6 | 4.03 s | 126.74 s | 24.0/min | 3.08 GiB |
| Original 9 | BLIP Base | 5/9 | 0 | 7.2 | 4.52 s | 12.20 s | 62.5/min | 1.47 GiB |
| Original 9 | Florence-2 Base FT | 6/9 | 1 | 23.0 | 5.31 s | 28.37 s | 20.8/min | 2.60 GiB |

The original nine are included in the 50. Both runs of each model produced
identical captions on those nine. The larger sample reversed the ranking.
Both models found 26 targets, BLIP alone found 11, Florence alone found six
and both missed seven. Neither generated any new writes on the second pass.

### What the searches reveal

- **Useful detail.** Florence named the camera and tripod, identified the
  fountain and umbrella and described the lights and towers around the rocket.
  BLIP named a bald eagle and a barn owl where Florence said bird and owl.
  Florence frequently repeated “In this image we can see”. Word count includes
  this filler.
- **Vocabulary.** iCatalog uses case-insensitive substrings. “mountain”
  matches “mountains”. The query “motorcycle” misses “motorbike”, and
  “scissors” misses “scissor”. BLIP described a commercial jet without using
  “airplane”. The deep field caption “a large cluster of galaxies” misses
  “stars” despite describing the scene.
- **Errors visible in the images.** BLIP invented a jet rider in the fountain
  spray and a clock on a chair whose back bears an embroidered N. It called
  the umbrella a sail. Florence called the blurred clock a ball and the
  astronaut's suit a dress. Both added unsupported clothing details to the
  photographer. Review the image before using a caption as factual metadata.
- **Other matches.** Each search had one intended target. Additional results
  can be useful. Florence returned the astronaut for “rocket” because there
  is a shuttle in the background. Both found the snow-covered volcano for
  “mountain”. BLIP returned the church, pagoda and chair for “clock” but
  missed the clock itself.

## Reproduce the comparison

Tested on an Apple M1 Max with 64 GiB RAM, macOS arm64, Rust release build,
Candle on CPU. Each run used one model in a fresh process and a separate
temporary catalogue. The [50 images and terms](description-samples.md) were
fixed before comparing the captions. The benchmark imports numeric filenames,
generates oriented JPEG previews and removes the imported originals before
timing. It reopens the catalogue and runs `find --description-only` for each
term. A hit means the target image appeared in those results. This measures
retrieval for the chosen words. The observations above come from visual
review, with no formal factual accuracy score.

[Install the models](development.md#local-image-descriptions), then run
from the repository root. On macOS, measure the built executable directly
to exclude compilation from peak memory.

```sh
task benchmark:descriptions -- blip
/usr/bin/time -l target/release/examples/benchmark_descriptions florence2
/usr/bin/time -l target/release/examples/benchmark_descriptions blip
/usr/bin/time -l target/release/examples/benchmark_descriptions smolvlm
```

Append `--original` to run the nine-image subset. The first-result timer
includes local model verification and loading. Total time covers generation
through the last save. Peak resident size covers the whole process, including
import and preview preparation. These are single runs. Timings vary with
system load. This small collection cannot predict performance on a NAS
or the distribution of subjects in a personal catalogue.

## SmolVLM captions from 19 December

The hit column reports the result of searching for each term after reopening
the temporary catalogue. The text is exactly what the v2 pipeline saved.

<details>
<summary>Show all 50 SmolVLM captions</summary>

| Term | Result | SmolVLM-500M-Instruct |
|---|---|---|
| astronaut | Miss | A woman in an orange space suit with a nameplate reading "NASA" is smiling and holding a helmet in her right hand. |
| camera | Hit | A man is holding a camera on a tripod in front of a grassy field. |
| cat | Hit | A cat with wide green eyes, a pink nose, and a white and brown striped face. |
| clock | Miss | A white sphere is in the center of a grey background. |
| coffee | Hit | A cup of coffee with a saucer on a wooden table. |
| horse | Hit | A black silhouette of a horse. |
| stars | Hit | A galaxy filled with stars and galaxies. |
| rocket | Hit | A rocket is visible in the middle of a construction site. |
| mountain | Hit | A mountain with trees in front of it. |
| waterfall | Hit | A waterfall. |
| desert | Hit | A dry tree in the middle of a desert. |
| volcano | Miss | A snow-covered mountain with a prominent peak. |
| beach | Hit | Possibly a beach with people on it. |
| forest | Hit | A narrow dirt road runs through a dense forest. |
| canyon | Hit | A high-angle outdoor shot shows a canyon with a flat-topped mesa in the distance, a small patch of green vegetation at the top of the frame, and a vast expanse of red-and-white layered rock strata below. |
| iceberg | Miss | A large, icy archway in the middle of a vast, expansive body of water. |
| rainbow | Miss | A picturesque rural landscape dominated by a lush green field stretching towards the horizon. |
| lighthouse | Hit | Possibly a tall, cylindrical lighthouse with a red and white striped body. |
| castle | Miss | Possibly a large, multi-storied building with a dark, spooky, gothic-style architecture. |
| bridge | Hit | A bright red suspension bridge spans a body of water, with a clear blue sky above and green hills in the background. |
| windmill | Hit | A windmill, which is green and black in color. |
| church | Hit | A large, historic church with intricate carvings and a tall spire. |
| skyscraper | Hit | A tall, blue skyscraper with a square window on the left. |
| pagoda | Hit | A tall, multi-tiered pagoda with a green lawn in front of it. |
| fountain | Hit | Possibly a fountain in a park. |
| giraffe | Hit | A giraffe is walking on a dirt ground in front of a wooden fence. |
| elephant | Hit | An elephant is standing in a grassy area. |
| zebra | Hit | A zebra is in the foreground, looking left, with grass and blue sky in the background. |
| butterfly | Hit | A butterfly on a flower. |
| eagle | Hit | An eagle is perched on a branch of a tree. |
| owl | Hit | An owl with distinct features such as large round eyes, a white face, and a brown and white body. |
| squirrel | Hit | A squirrel standing on its hind legs, looking left, with a blurred background. |
| flamingo | Hit | A large flock of flamingos stand in a shallow body of water, their long pink legs and necks stretching out in various directions. |
| panda | Hit | A panda bear, sitting on a wooden platform. |
| bicycle | Hit | A bicycle is parked on a sidewalk. |
| motorcycle | Hit | A black Harley Davidson Sportster motorcycle is parked on a grey asphalt road. |
| train | Hit | A train on a railway track. |
| helicopter | Hit | A yellow helicopter with a red stripe and the word "PARK" on the tail is flying in the sky. |
| airplane | Miss | A British Airways plane is flying in the sky with clouds below it. |
| tractor | Hit | A red tractor parked beside a house. |
| sailboat | Hit | A white sailboat is on a calm body of water. |
| balloon | Hit | A group of people standing in front of a large number of hot air balloons. |
| apple | Hit | A red apple sits on a white plate. |
| teapot | Hit | A teapot with intricate designs on its lid and body. |
| guitar | Hit | A guitar. |
| piano | Hit | A piano in a museum. |
| violin | Hit | A person holding a violin. |
| umbrella | Miss | A black fabric with a triangular shape is placed against a white background. |
| scissors | Hit | A pair of scissors placed on a wooden surface. |
| chair | Hit | Two chairs are placed side by side, with the right chair having a circular emblem on its back. |

</details>

## Original BLIP and Florence-2 captions from 17 December

The second column shows which model retrieved the target using the word
in the first column. Text includes the original model errors.

| Term | Hit | BLIP Base | Florence-2 Base FT, detailed caption |
|---|---|---|---|
| astronaut | Neither | a young man in an orange space suit | In this image I can see a woman wearing orange color dress and I can also see a helmet in black color and I see something is written on her dress and she is smiling. In the background I can a flag and a rocket on a black color thing. |
| camera | Florence | a man in a suit and tie is taking a photo | In this image I can see a person wearing black color dress is standing and holding a camera in his hand. I can also see a tripod stand, few trees, few buildings and the sky is in white color. |
| cat | Both | a cat with green eyes | In this image I can see a cat which is in brown and white color. |
| clock | Neither | a black and white photo of a circular object | In this image we can see a ball. |
| coffee | BLIP | a cup of coffee | In this image I can see a cup and a spoon on a saucer. The saucer is in red color. The cup is in white color. |
| horse | Both | a horse silhouette on a white background | In this image we can see a black color horse. |
| stars | Florence | a large cluster of galaxies | In this image we can see the stars in the sky. |
| rocket | Both | a space rocket is sitting on a platform | In this image we can see a rocket on the ground. We can also see some towers, a group of lights and the sky which looks cloudy. |
| mountain | Both | a mountain with a reflection in the water | In this image we can see a lake. In the background, we can also see some trees, mountains and the sky. |
| waterfall | Both | a small waterfall in the woods | In this image we can see a waterfall. On the right and left side of the image we have rocks and trees. |
| desert | BLIP | a dead tree in a barren desert | In this image we can see a tree on the ground. In the background, we can also see the sand and the sky. |
| volcano | Neither | a mountain covered in snow and a cloud | In this image we can see a mountain covered with snow. In the background there is sky with clouds. |
| beach | BLIP | a group of people on a beach | In this image we can see a few people, among them some are sitting and some are standing, there are some rocks, in the background, we can also see the water, there is the sky. |
| forest | BLIP | a dirt path through a forest with trees | In this image we can see a path. On both sides of the path there are trees. |
| canyon | BLIP | a view of a canyon with a lake in the middle | In this image we can see the mountains. We can also see some plants, water, trees and the sky which looks cloudy. |
| iceberg | Both | a large iceberg in the water | In this image we can see an iceberg. At the bottom of the image there is water. In the background of the images there are mountains and sky. |
| rainbow | Both | a rainbow appears over a small town | In this image we can see some houses, trees, grass, poles, vehicles, mountains, rainbow and the sky. |
| lighthouse | BLIP | a lighthouse on a hill with trees in the background | In this image we can see a tower, trees, grass and sky. |
| castle | BLIP | a castle with a tower | In this image we can see a building, there are some trees, plants, grass, there is a fence, also we can the sky. |
| bridge | Both | the golden gate bridge in san, california | In this image we can see a bridge, there are some trees, plants, grass, water, mountains, and the sky with clouds in the background. |
| windmill | Both | a windmill in the water | In this image we can see windmills, houses, trees, water and sky with clouds. |
| church | Neither | a large building with a clock on the front | In this image we can see a building with windows, pillars, arches, railings and a few people are walking on the ground. In the background, we can also see a tree, a board with some text and the sky. |
| skyscraper | Neither | a tall building with a glass window | In this image we can see a building. In the background there is sky. |
| pagoda | Neither | a tall tower with a clock on top | In this image we can see a building with pillars, windows, railings and a roof. We can also see some plants, grass, a group of trees and the sky which looks cloudy. |
| fountain | Florence | a man is riding a jet in the water | In this image we can see a fountain. In the background there are trees. At the bottom there is water. |
| giraffe | Florence | a gife walking on a dirt road | In this image we can see a giraffe on the ground. In the background we can also see some stones, plants, grass, wooden logs and also the fence. |
| elephant | Both | an elephant standing in a field with a gaze in the background | In this image we can see an elephant on the ground. In the background, we can also see a shed, fence, trees and the sky. |
| zebra | Both | a zebra standing in a field of grass | In this image we can see a zebra. In the background there is grass and sky. |
| butterfly | Both | a butterfly is sitting on a flower | In this image we can see a butterfly on the flowers. In the background there are plants. |
| eagle | BLIP | a bald eagle perched on a tree branch | In this image we can see a bird on the branch of a tree. In the background, we can also see some dried leaves. |
| owl | Both | a close up of a barn owl | In this image we can see an owl. In the background it is blur. |
| squirrel | Both | a squirrel standing on a rock | In this image we can see a squirrel. |
| flamingo | BLIP | a large group of flamingos walking on a beach | In this image we can see many birds. In the back there is water. Also there is grass. |
| panda | Both | a panda bear eating bamboo sticks in a zoo | In this image we can see a panda sitting on the wooden logs. In the background we can also see some plants and grass. |
| bicycle | Both | a bicycle parked on the sidewalk in front of a restaurant | In this image I can see a bicycle on the road. I can also see a tree, a pole, a board, a building, a car and few lights. |
| motorcycle | BLIP | a motorcycle parked on the side of the road | In this image we can see a motorbike on the road. In the background there are trees, poles and a wall. |
| train | Both | a train is traveling down the tracks in the country | In this image we can see a train on the railway track. We can also see some grass, a street pole, some wooden logs, a trash bin, some cars parked on the road, some houses with roof, some poles, wires, a group of trees, the sky which looks cloudy. |
| helicopter | Both | a helicopter flying in the sky | In this image we can see a helicopter flying in the sky. |
| airplane | Florence | a large commercial jet flying through the clouds | In this image we can see an airplane flying in the sky. |
| tractor | Both | a tractor parked in front of a barn | In this image we can see a tractor on the ground. In the background, we can also see a house, a ladder, a table with some objects on it, a group of containers, a box, a window, a tree and the sky. |
| sailboat | Neither | a sailer is out on the water | In this image we can see a boat on the water. In the background, we can also see some trees and the sky. |
| balloon | Both | a group of people standing around a bunch of hot air balloons | In this image we can see many people. There are many hot air balloons. There is a dark background. |
| apple | Both | a red apple sitting on a white plate | In this image we can see an apple on the plate. |
| teapot | Both | a silver teapot with a lid and a handle | In this image I can see a teapot. I can also see this image is in black and white. |
| guitar | Both | a close up of a guitar strings | In this image I can see a guitar. |
| piano | Both | a piano and a piano stand in a room | In this image I can see a piano, a stool, a table, a board, a stand, a chair, a cupboard, a ship on the cupboard and a window. Through the window I can a chair and trees. |
| violin | Both | a woman in a striped shirt holding a violin | In this image I can see a person is holding a violin. |
| umbrella | Florence | a black and white photo of a sail | In this image we can see an umbrella. |
| scissors | BLIP | a pair of scissors on a wooden table | In this image we can see a scissor placed on the wooden surface. |
| chair | Both | two chairs with a clock on the back | In this image I can see two chairs. In the background I can the wall. This image is black and white in color. |
