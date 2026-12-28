# Liquid Glass mockup

A design draft for a glass look in Arke, like the one on the iPhone. It is a drawing only: nothing
in the app uses it yet.

Open [index.html](index.html) in Chrome or Edge to try the settings: theme, glass blur, and
distortion at the edges. Other browsers may not draw the distortion.

| Dark | Light |
| --- | --- |
| ![Dark theme with a file's menu open](dark.webp) | ![Light theme while files are copied](light.webp) |

![The switches, buttons, cards and dialog in glass](elements.webp)

## What is glass

- The sidebar, workspaces, toolbar, path, search, menus, the copy card and dialogs are glass.
- The list stays on a dense background, so names are easy to read.
- Cut, copy, rename and delete move to a bar that floats over the list while something is selected.

## Settings

| Setting | Values | Default |
| --- | --- | --- |
| Theme | System, light, dark (Arke has this one already) | System |
| Glass blur | 0 to 100% | 50% |
| Edge distortion | 0 to 100% | 50% |

Below 50% blur the glass gets a denser fill, so that text on it stays readable.

## What it needs in the code

- GPUI blurs shadows only. Blurring and bending what is under an element needs a new pass in its
  renderer, kept as a patch ([third_party/README.md](../../third_party/README.md)).
- Menus are windows of their own, so glass drawn inside the main window doesn't reach them.
