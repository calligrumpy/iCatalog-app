# Description benchmark images

The [sample list](../crates/icatalog-engine/examples/benchmark_descriptions/samples.rs)
pins a download URL, a SHA-256 digest and one English search term per image.
The opt-in benchmark caches downloads in `target/description-images/`.
No image files are bundled with iCatalog.

The terms name visible subjects. A caption may use a synonym or describe a
different part of the scene. A missed search alone cannot tell you whether
the caption was accurate. These 50 images are a small comparison set, with
no claim to represent a typical catalogue.

## Original nine

The first eight images come from [scikit-image v0.24.0](https://github.com/scikit-image/scikit-image/tree/v0.24.0/skimage/data).
See the [sample credits](https://scikit-image.org/docs/stable/api/skimage.data.html)
and [attribution register](../ATTRIBUTION.md) for their public-domain or CC0 status.
NASA supplied the astronaut and Hubble images, Lav Varshney the camera,
Stefan van der Walt the cat and clock, Rachel Michetti the coffee,
Andreas Preuss the horse and SpaceX the rocket. The mountain image is
[Tetons reflected in String Lake](https://commons.wikimedia.org/wiki/File:Tetons_reflected_in_String_Lake_%2848877043197%29.jpg),
a public-domain photograph credited to NPS/Adams, Grand Teton National Park.

## Additional 41 photographs

Each search term links to its Wikimedia Commons file page and credit record.
On 17 December 2026, the Commons API reported [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)
for all 41 files. Their downloaded bytes matched the source SHA-1 digests.
These JPEGs total 74,594,880 bytes, with no single download over 6 MB.

| Subject group | Search term and source | Credit |
|---|---|---|
| Landscape | [waterfall](https://commons.wikimedia.org/wiki/File:Waterfall_%28234458271%29.jpeg) | Christian Stankevitz |
| Landscape | [desert](https://commons.wikimedia.org/wiki/File:Desert_-_Namibia.jpg) | katja |
| Landscape | [volcano](https://commons.wikimedia.org/wiki/File:Volcano_in_Kamchatka_in_Russia_-_2785499.jpg) | Natalia Kollegova |
| Landscape | [beach](https://commons.wikimedia.org/wiki/File:Beach_-_Monterey,_CA_-_DSC06774.JPG) | Daderot |
| Landscape | [forest](https://commons.wikimedia.org/wiki/File:Forest_%28210376207%29.jpeg) | Klaudia |
| Landscape | [canyon](https://commons.wikimedia.org/wiki/File:Canyon_and_the_La_Sal_Mountains_from_Basin_Overlook,_Dead_Horse_Point_State_Park,_Utah.jpg) | Z3lvs |
| Landscape | [iceberg](https://commons.wikimedia.org/wiki/File:Iceberg_arch_-_antarctica_peninsula_-_2000.jpg) | Rick1977boston |
| Landscape | [rainbow](https://commons.wikimedia.org/wiki/File:Rainbow_over_Combe_Martin.jpg) | Poliphilo |
| Architecture | [lighthouse](https://commons.wikimedia.org/wiki/File:Lighthouse_Ameland_2025.jpg) | Weetjesman |
| Architecture | [castle](https://commons.wikimedia.org/wiki/File:Neuschwanstein_130713.JPG) | Angela Huster |
| Architecture | [bridge](https://commons.wikimedia.org/wiki/File:Golden_Gate_Bridge_123.jpg) | 18tegtki |
| Architecture | [windmill](https://commons.wikimedia.org/wiki/File:Windmills_%28208594281%29.jpeg) | Ian Dixon |
| Architecture | [church](https://commons.wikimedia.org/wiki/File:Church_%28193155059%29.jpeg) | Harish Nair |
| Architecture | [skyscraper](https://commons.wikimedia.org/wiki/File:Skyscraper_in_S%C3%A3o_Paulo.jpg) | Wilfredo Rodríguez (Wilfredor) |
| Architecture | [pagoda](https://commons.wikimedia.org/wiki/File:Pagoda_-_Kew_Gardens,_London_-_DSC03030.jpg) | Daderot |
| Architecture | [fountain](https://commons.wikimedia.org/wiki/File:Fountain_%2820046856264%29.jpg) | Michael Pardo |
| Wildlife | [giraffe](https://commons.wikimedia.org/wiki/File:Giraffe_-_Auckland_Zoo_-_Auckland,_NZ_-_DSC07024.jpg) | Daderot |
| Wildlife | [elephant](https://commons.wikimedia.org/wiki/File:Elephant_-_Jardim_Zool%C3%B3gico_de_Bras%C3%ADlia_-_DSC09800.JPG) | Daderot |
| Wildlife | [zebra](https://commons.wikimedia.org/wiki/File:Zebra_Africa.jpg) | safaritravelplus |
| Wildlife | [butterfly](https://commons.wikimedia.org/wiki/File:Butterfly_20.jpg) | Andreas Lattmann |
| Wildlife | [eagle](https://commons.wikimedia.org/wiki/File:Bald_Eagle_%28198444577%29.jpeg) | Jocelyn Anderson |
| Wildlife | [owl](https://commons.wikimedia.org/wiki/File:Owl_%28217359935%29.jpeg) | João Cautela |
| Wildlife | [squirrel](https://commons.wikimedia.org/wiki/File:Squirrel_%28166071817%29.jpeg) | Henryk Niestrój |
| Wildlife | [flamingo](https://commons.wikimedia.org/wiki/File:Flamingo_close-up.jpg) | Kate Bazhenova83 |
| Wildlife | [panda](https://commons.wikimedia.org/wiki/File:Panda_-_Aibao.jpg) | CHENG SHIYI |
| Vehicles | [bicycle](https://commons.wikimedia.org/wiki/File:Bicycle_%28192328883%29.jpeg) | A M |
| Vehicles | [motorcycle](https://commons.wikimedia.org/wiki/File:Harley_Davidson_883R_%282008%29.jpg) | Incalum |
| Vehicles | [train](https://commons.wikimedia.org/wiki/File:Steam_train_Viseu_de_Sus.jpg) | Jan Pešula |
| Vehicles | [helicopter](https://commons.wikimedia.org/wiki/File:Helicopter_20160704_P1070257.jpg) | RudiMag |
| Vehicles | [airplane](https://commons.wikimedia.org/wiki/File:Boeing_747_%28157510451%29.jpeg) | Etienne Verhellen |
| Vehicles | [tractor](https://commons.wikimedia.org/wiki/File:Tractor_at_Hillview_Farms_in_NJ.jpg) | Tomwsulcer |
| Vehicles | [sailboat](https://commons.wikimedia.org/wiki/File:Sailing_Boat_%28179369217%29.jpeg) | Nils Söderman |
| Vehicles | [balloon](https://commons.wikimedia.org/wiki/File:Hot_Air_Balloon_Glow.JPG) | NoTalkMan |
| Everyday objects | [apple](https://commons.wikimedia.org/wiki/File:Red_apple_on_a_plate_2017_A.jpg) | Fructibus |
| Everyday objects | [teapot](https://commons.wikimedia.org/wiki/File:Teapot_%28part_of_a_service%29_MET_119107.jpg) | The Metropolitan Museum of Art, J. Spode |
| Everyday objects | [guitar](https://commons.wikimedia.org/wiki/File:Guitar_3.jpg) | San906 |
| Everyday objects | [piano](https://commons.wikimedia.org/wiki/File:Piano_-_Blithewold_Mansion_-_Bristol,_RI_-_PXL_20230504_162639908.jpg) | Daderot |
| Everyday objects | [violin](https://commons.wikimedia.org/wiki/File:Violin_%28139307167%29.jpeg) | Michael Tighe |
| Everyday objects | [umbrella](https://commons.wikimedia.org/wiki/File:Umbrella_%2827173731681%29.jpg) | Mustang Joe |
| Everyday objects | [scissors](https://commons.wikimedia.org/wiki/File:Scissors_-_public_domain_01.jpg) | Oto Zapletal |
| Everyday objects | [chair](https://commons.wikimedia.org/wiki/File:Chair_%28one_of_a_pair%29_MET_32416.jpg) | The Metropolitan Museum of Art, Beauvais Tapestry Manufactory |
