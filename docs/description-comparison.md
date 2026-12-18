# Local image description comparison

On this Mac, **BLIP Base is the better default for subject searches**. It
retrieved five more of the 50 target images and finished in less than half
the time. Florence-2 Base FT is worth trying on selected images when you
want more context. For a cup of coffee it named the spoon, saucer and
colours, yet omitted the word “coffee”.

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

### Reproduce the comparison

Tested on an Apple M1 Max with 64 GiB RAM, macOS arm64, Rust release build,
Candle on CPU. Each run used one model in a fresh process and a separate
temporary catalogue. The [50 images and terms](description-samples.md) were
fixed before comparing the captions. The benchmark imports numeric filenames,
generates oriented JPEG previews and removes the imported originals before
timing. It reopens the catalogue and runs `find --description-only` for each
term. A hit means the target image appeared in those results. This measures
retrieval for the chosen words. The observations above come from visual
review, with no formal factual accuracy score.

[Install both models](development.md#local-image-descriptions), then run
from the repository root. On macOS, measure the built executable directly
to exclude compilation from peak memory.

```sh
task benchmark:descriptions -- blip
/usr/bin/time -l target/release/examples/benchmark_descriptions florence2
/usr/bin/time -l target/release/examples/benchmark_descriptions blip
```

Append `--original` to run the nine-image subset. The first-result timer
includes local model verification and loading. Total time covers generation
through the last save. Peak resident size covers the whole process, including
import and preview preparation. These are single runs. Timings vary with
system load. This small collection cannot predict performance on a NAS
or the distribution of subjects in a personal catalogue.

## Captions as generated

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
