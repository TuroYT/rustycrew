# The site

The pages at <https://turoyt.github.io/rustycrew/>: a home page, the guide of `docs/guide`, and the
web client with a made-up server inside. HTML, CSS, JavaScript and Rust, all in this repository.

## Direction

1. The crew is a gear of eight panes, one agent each. It opens on the one that needs you.
2. What moves is the product: the panes, the desktop window and the phone share one made-up server.
3. A press on Approve on the phone lets the desktop go on. The visitor may do it, or watch it done.
4. Metal is for what is built: the gear, the parts of the program and the plate the name is cut from.
5. Orange is hot metal, or the one line that needs you. Never a button, a link or a background.
6. The app is dark on this page in both themes. The page around it follows the system.
7. Crewcut, drawn from the letters of the icon, is for titles. B612 is for text, Inter for the app.
8. Scenes follow the scroll and never take it. Nothing scrolls the page by itself.
9. Every scene has a still that tells the same: for reduced motion, without JavaScript, at first paint.
10. The text comes first and alone. The rest loads after it and moves nothing.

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
python3 site/build.py --app target/site-app
```

The site is then in `target/site`. It works in a sub-folder, so serve it in one:

```sh
mkdir -p target/www && ln -sfn ../site target/www/rustycrew
python3 -m http.server --directory target/www
```

and open <http://127.0.0.1:8000/rustycrew/>. Without `--app` the pages are built all the same and the
demo says that it is missing. `build.py` fails on a link that leads nowhere.

## The feature `demo`

It builds the server of `crates/web/src/demo` into the client, which then never opens a connection,
keeps its settings in memory and its address in the query (`?at=/t/abc`), because a static host knows
one page only. Without the feature a release has none of it. `demo/crew.json` holds the eight
threads. The page draws its panes from the same file.

## Files

| | |
| --- | --- |
| `index.html`, `demo.html` | The pages. `build.py` fills the comments in them. |
| `js/home.js` | Starts the scenes: `panes`, `stage`, `parts`, `name` |
| `js/crew.js`, `understudy.js` | The eight threads: played by the page first, then by the real client |
| `js/clients.js` | The two frames of the desktop and the phone |
| `js/metal.js`, `gear.js`, `plate.js` | One WebGL canvas, lent to one scene at a time |
| `js/guide.js` | The menu and the search of the guide |
| `tools/pictures.py` | Makes the stills and the pictures for links again. Run it when the client looks different. |
| `tools/check.py` | Opens every page in Chrome: console, width, contrast, requests |
| `tools/letters.py`, `crewcut.py` | Draw the letters of the plate and the font from the icon |

The fonts are served from here. B612 and Inter are under the SIL Open Font License, next to them.

## Publish

`.github/workflows/pages.yml` builds and publishes on a push to `main`, once Settings > Pages >
Source is set to GitHub Actions. Until then it only builds.

With the first release, the download goes in two places of `index.html`: the first button of the
opening (`.acts`) and the paragraph under "Build it." (`#build`). `.fine` says that there is no
release yet. Remove it then.
