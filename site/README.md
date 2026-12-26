# The site

The pages at <https://turoyt.github.io/rustycrew/>: a home page, the guide of `docs/guide`, and the
web client with a made-up server inside. HTML, CSS, JavaScript and Rust, all in this repository.

## Direction

1. The crew is a gear of eight panes, one agent each. It opens on the one that needs you.
2. What moves is the product: the panes, the desktop window and the phone share one made-up server.
3. A press on Approve on the phone lets the desktop go on. If the visitor does not press, the page does
   after six seconds, with a drawn pointer, and says so. Whoever starts to use it is left alone.
4. Metal is for what is built: the gear, the parts of the program and the plate the name is cut from.
5. Orange is hot metal, or what needs you: the line under the title and Approve in the app. Never a
   link or a background.
6. The colours and the fonts are those of the app: RC Cut for titles, Atkinson Hyperlegible for the
   rest. The app is dark on this page in both themes. The page around it follows the system.
7. The letters on the plate are drawings after the logo, and no font. They are what the scene cuts,
   down to the gear in place of the C.
8. Scenes follow the scroll and never take it. Nothing scrolls the page by itself.
9. Every scene has a still that tells the same: for reduced motion, without JavaScript, at first paint.
10. The text comes first and alone. The rest loads after it, moves nothing and never takes the
    keyboard. Everything can be reached with it.

11. The title says what this is: unofficial, lighter, T3 Code, Rust, no telemetry. The same sentence
    is in `<title>`, in the picture for links and at the top of the README.
12. A figure stands beside what explains it. T3 Code is compared with respect, and what it does more
    is said in the same place.

## Build

The pages need Python 3 and one package:

```sh
pip install --require-hashes -r site/requirements.txt
```

The client needs [Trunk](https://trunkrs.dev), like the normal one, and its feature `demo`:

```sh
cd crates/web
trunk build --release --features demo --public-url ./ --dist "$PWD/../../target/site-app"
cd ../..
sh scripts/third-party-licenses.sh target/THIRD_PARTY_LICENSES.txt
python3 site/build.py --app target/site-app --licenses target/THIRD_PARTY_LICENSES.txt
```

The site is then in `target/site`. It works in a sub-folder, so serve it in one:

```sh
mkdir -p target/www && ln -sfn ../site target/www/rustycrew
python3 -m http.server --directory target/www
```

and open <http://127.0.0.1:8000/rustycrew/>. Without `--app` the pages are built all the same and the
demo says that it is missing. `build.py` fails on a link that leads nowhere.

The site hands out the compiled client, so it must also hand out the licences of what is in it: that
is the page `licences/`. The script that collects them needs `cargo-about`.

## The feature `demo`

It builds the server of `crates/web/src/demo` into the client, which then never opens a connection,
keeps its settings in memory and its address in the query (`?at=/t/abc`), because a static host knows
one page only. Without the feature a release has none of it. `demo/crew.json` holds the eight
threads, and `demo/shelf.json` those that are done. The page draws its panes from the first file. The
page `demo/` plays the same story and opens on the thread `migrations`.

## Files

| | |
| --- | --- |
| `index.html`, `demo.html` | The pages. `build.py` fills the comments in them. |
| `js/home.js` | Starts the scenes: `panes`, `stage`, `parts`, `name` |
| `js/crew.js`, `understudy.js` | The eight threads: played by the page first, then by the real client |
| `js/clients.js` | The two frames of the desktop and the phone |
| `js/hand.js` | The pointer that presses when nobody does |
| `js/metal.js`, `gear.js`, `plate.js` | One WebGL canvas, lent to one scene at a time |
| `js/weight.js` | Lets the gears of the stacks drop into place |
| `js/guide.js` | The menu and the search of the guide |
| `tools/pictures.py` | Makes the stills and the pictures for links again. Run it when the client looks different. |
| `tools/check.py` | Opens every page in Chrome: console, width, contrast, requests. Then uses the home page: keyboard, focus, the right thread, small windows |
| `tools/letters.py` | Draws the letters of the plate from the icon |
| `weight.json` | The sizes of both programs, which the stacks and the text beside them are made from. `README.md` and `docs/guide/faq.md` name some of them too: change them together. |

The fonts are served from here. They are under the SIL Open Font License, next to them.

## Publish

`.github/workflows/pages.yml` builds and publishes on a push to `main`, once Settings > Pages >
Source is set to GitHub Actions. Until then it only builds.

The README links to the site and to the demo, and those links lead nowhere before the first
publication. So do these in one sitting:

1. Set Settings > Pages > Source to GitHub Actions.
2. Merge the branch into `main`. If the workflow "Site" does not start by itself, run it by hand.
3. When it is done, open <https://turoyt.github.io/rustycrew/> and
   <https://turoyt.github.io/rustycrew/demo/>.
4. In the settings of the repository, put the first address as its website, and upload
   `assets/social-preview.png` as its social preview.
5. In Settings > Security, turn on "Private vulnerability reporting", which `SECURITY.md` relies on.

With the first release, the download goes in two places of `index.html`: the first button of the
opening (`.acts`) and the paragraph under "Build it." (`#build`). `.fine` says that there is no
release yet. Remove it then.
