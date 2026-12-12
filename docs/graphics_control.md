# Graphics control (experimental)

The **Graphics** page groups manual graphics, text layers, the program logo,
cache settings and filename automation in four vertical tabs: Graphics, Program
Logo, Settings and Automation. The former `/message` link redirects to the
Graphics tab. Legacy text presets are migrated into manual text layers; direct
text-preset APIs no longer exist.

## Manual graphics

Select a local PNG, AVIF, GIF or video from channel storage. The editor displays
source resolution and duration when available. Set a layer ID, program-pixel
position, optional source size, opacity, z-index and fade/source repetition settings.
The placement preview supports dragging and arrow keys (2 pixels, Shift: 10 pixels).
Its corner handles resize proportionally using the source aspect ratio and enables
source-size override. The handle also supports arrow keys (2 program pixels of
width, Shift: 10). Sizes stay even and within 2..8192 pixels for YUVA composition.
Fit into program canvas makes oversized graphics fully visible and their handles
reachable. Position and size controls stay in sync. Save/Take or a fresh clip start
applies a changed source size or scaling filter; Apply layout and fades does not reload source assets.
It is a browser placement aid: it does not simulate the video background, exact
compositing colors, fades or source timing. Browser-incompatible codecs retain an
editable position rectangle when metadata is available.

**Take** prepares a source off the video thread and replaces the same manual layer
only after preparation succeeds. Untimed manual graphics hold until stopped;
finite duration and repetition use the same timing rules as playlist graphics.
**Stop** uses that take's fade-out and changes the button to **Start**.
**Start** restarts the prepared source, duration and fade-in from the beginning,
retaining its current saved layout. Already prepared
matching sources are reused; after a restart or saved source change they are
prepared on demand. **Clear** removes the layer immediately. **Show/hide** only
hides the layer in the editor canvas; it never affects preparation, playback or
program rendering. Running layers always render, regardless of visibility.
Layout updates also preserve the source clock. At most eight manual layers are kept.
HTML layers also offer **Reload page**, which navigates the browser back to its
source without re-preparing the layer, retiming fades or restarting playout. CEF
reloads the page automatically when its renderer process terminates, so a crashed
page can recover without a channel restart.

Manual layer definitions, names, requested running state and editor-canvas
visibility are saved per channel. **Save settings** is available while the channel is stopped and does
not change current playback; **Take** saves and starts the edited definition.
Each layer has its own DaisyUI collapse editor. Polling does not overwrite unsaved
edits. **Apply layout and fades** saves/applies position, opacity, z-index and fade times.
New fade times are used by subsequent Stop commands, including
after Save settings. This does not reload the source, restart its animation,
retime scheduled presentations or alter a fade already in progress. Source and
finite-duration settings still take effect on the next Take/Start.

Selecting a layer adds a compact toolbar above the canvas: move, resize, crop,
use full source while cropping, fit, center and open the full layer dialog. Resize
mode exposes the edge and corner handles; crop mode puts drag handles directly on
the layer in the canvas, with no separate crop dialog. Cropping an HTML layer
edits its visible region of the browser viewport; cropping other sources edits
the decoded source rectangle. A plain media crop keeps the layer's placed `size`,
and the crop rectangle is locked to that aspect ratio, so cropping never stretches
or collapses the image/video. Resizing or fitting a cropped plain layer reshapes
the crop instead of changing which source pixels are shown; disabling crop
remembers the region so re-enabling crop restores it. Dragging an HTML crop handle
past the viewport grows the viewport and scales the crop with it.

Channel stops release runtime resources without deleting settings. On restart,
running layers prepare in the background and begin again with fade-in, including
layers hidden in the editor canvas. Stopped layers load settings only. Fade
progress and source position are not stored.
Missing/broken sources report a per-layer error without failing program playback
or other layers. Clear/Clear all also delete the stored definitions.
They do not change playlist graphics or the program logo. Within the manual
group, `(z_index, layer ID)` determines order. The program order is logo,
playlist graphics, manual graphics, configured text, runtime text. Desktop,
recordings and encoders use the shared program frame; HLS still composites the
largest rendition before downscaling.

The UI shows preparation progress while Take is pending and reports errors without
removing previously working graphics. Status is refreshed once per second while
this tab is mounted. A revision conflict requires refreshing before retrying; the
UI refreshes status after every command. Navigating away does not clear graphics.

### Text layers

Text layers use the same manual editor and canvas placement as image/video layers.
They support multiline text, font family/weight/size/spacing, text color and
opacity, an optional background box, scroll settings, fades, position, opacity,
z-index and crop. Playlist text layers can also derive their content from the clip
filename with `use_filename` and `filename_regex`.

## Program Logo

All existing logo settings have moved from General Settings to **Graphics → Program
Logo**. A link remains in General Settings. Animated sources continue looping.
Saving updates only the program-logo settings, including high-quality scaling,
even if other settings have unsaved edits.
Editing requires channel/global administrator rights; authorized channel users can
view the settings. Logo changes apply during playback and live ingest without a
channel restart. New files and sizes are prepared in the background; the active
logo continues until the replacement is ready. Failed replacements retain the
working source. Position and opacity changes reuse decoded pixels and preserve
the animation clock, including hide/show via zero opacity. Destination-relative
placement and largest-rendition HLS composition remain unchanged.

One lazy, tracked logo-update worker handles preparation handoff and decoder
retirement. It parks while idle, keeps only the latest request and one pending
replacement, and uses the channel preparation budget/lifecycle. Frame processing
only polls ready results; it performs no file I/O, decoder joins or blocking
control-lock acquisition. Channel shutdown cancels/joins the worker through the
existing graphics preparation service. Other pending configuration changes can
still require a restart; editing the logo itself does not.

## Source processing and animation cache

Manual/playlist layers pick a per-layer **Scaling filter** (`fast`, `bilinear`,
`bicubic`, `lanczos` or `nearest`) that chooses the resampling kernel whenever a
source is scaled, including opaque video/GIF and cropped sources. `bilinear` is
the default and filters color and transparency together to avoid fringes; `fast`
is the cheapest and scales color and alpha independently; `lanczos` is the
sharpest and most expensive. Definitions that predate the filter keep their
**High quality scaling** switch (`true` maps to `bilinear`, `false` to `fast`).
Premultiplied sources are normalized on every path; this does not change the
fast YUVA frame blend.
Layer source-processing changes apply on the next Take/Start or clip start;
program-logo changes (the single `processing.logo_high_quality` switch) prepare
a replacement while playback continues.

**Graphics → Settings → Animation cache (MiB)** stores a per-channel,
per-source ceiling of 32–1024 MiB, default 128 MiB. Memory is allocated as needed;
the shared 256 MiB channel pixel/workspace budget still applies. Increasing this
ceiling does not guarantee complete caching: frame-count/time limits and channel
budget pressure can still select bounded background decoding.

Cache changes affect newly loaded sources. Use Take/Start to reload an existing
manual layer; playlist graphics use the new limit on the next clip preparation.
The program logo reloads in the background. No channel restart is required.
Saving cache settings requires channel/global administrator rights.

## Filename automation

**Graphics → Automation** stores channel rules for generating transient playlist
graphics from a clip's `basename`, full `path`, `title` or advertisement flag. Each
rule uses a Rust-compatible regular expression with named captures; the first
enabled match wins. Captures fill `{{name}}` placeholders in the rule's graphics
JSON. Exact placeholders are typed (numeric values become numbers and
`show`/`hide`, `on`/`off`, `yes`/`no`, `true`/`false` become booleans), while
placeholders inside longer strings stay strings. See
[filename automation](playlist_graphics.md#filename-automation) for the event
schema and an example.

Automation events are merged at clip start with clip-local graphics; duplicates
keep the clip-local event. Generated events are never saved into playlists. Saving
requires channel/global administrator rights and does not restart playout. The
preview endpoint runs a sample source/title/ad flag against the saved config or an
optional submitted rule draft.

## HTTP API

- `GET /api/graphics/{channel}` returns `revision`, `running`, the active program `canvas` and manual layer status. Each layer reports requested `running` state separately
  from `active` frames (including outgoing fades) and the editor-only `visible` flag.
  Take and Start set `running` to true immediately; only Stop sets it to false.
  Transparent or naturally completed graphics retain that requested state.
- `POST /api/graphics/{channel}` accepts an action with the last observed `revision`.
  Supported actions: `save`, `take`, `update`, `start`, `stop`, `reload`, `visibility`, `clear`, `clear_all`, `load`.
  `reload` navigates an already loaded HTML layer's browser back to its source and
  leaves its saved definition and timing unchanged.
  Save/Take accept `{action, revision, layer, name, settings}`; `settings` is a
  playlist Take definition with time fixed at zero. Legacy flattened Take bodies
  remain accepted. Status includes each layer's full `settings`, `name` and `error`.
  `load` accepts `{action, revision, layers: [{name, settings, running?, visible?}, ...]}`
  and replaces the whole saved layer set; layers are renumbered and their z-order
  follows the array order (top layer first). Saved `running`/`visible` states are
  preserved; when the channel is running, every layer marked running is taken
  immediately, including layers hidden in the editor canvas. Bare settings entries
  are still accepted.
- `GET /api/graphics/templates` returns saved templates with all picked layers.
  `POST /api/graphics/templates` accepts `{name, layers: [{name, settings, running?, visible?}, ...]}`
  and creates or replaces a template by name. `DELETE /api/graphics/templates/{id}`
  removes one, and `GET /api/graphics/templates/{id}/download` returns it as a single
  JSON file. All templates require the same roles as manual graphics controls.
- `PUT /api/playout/config/{channel}?scope=logo` saves only the program-logo fields,
  including `processing.logo_high_quality`.
- `PUT /api/playout/config/{channel}?scope=graphics_cache` saves only
  `processing.graphics_cache_mib` (32–1024).
- `PUT /api/playout/config/{channel}?scope=graphics_automation` saves only
  `graphics_automation`. All scoped requests use the `PlayoutConfig` body shape;
  unrelated fields are retained.
- `POST /api/graphics/{channel}/automation/preview` accepts `{source, title?, ad?,
config?}` and returns `{rule, captures, events}`. Without `config`, the channel's
  saved rules are used; with `config`, the draft is validated and dry-run without
  being saved. No playback state changes.

All routes enforce authentication and channel access. Manual operations permit the
same roles as existing text controls. Logo, cache and automation configuration retain administrator-only
writes.
Commands with obsolete revisions fail with 409. Preparation is limited to
two concurrent requests per channel, shares the channel's graphics resource budget,
and cancels restoration/preparation at channel shutdown. State-changing commands
are serialized per channel; DB snapshots and revision updates are transactional.
The video thread never waits for HTTP requests, file loading or a control mutex;
a busy control mutex retains the last frame snapshot. Immutable queued snapshots
remain valid after a control change. A bounded metadata pool reuses frame storage.

Reusable graphic templates store all picked layers in one JSON document and apply
as a whole-layer replacement. SVG, richer transitions and GPU/Servo remain
separate features in `.dev/graphics_todo.md`.

The position canvas uses a checkerboard to show transparency. While dragging or resizing, a graphic snaps to canvas edges and centers, and in the shared stage also to other layers' edges and centers, within six preview pixels. Alignment guides appear for every matching helper line. Arrow keys remain available for unsnapped fine adjustments. Undo (Ctrl+Z or the toolbar button) reverses the last move, resize or crop change for the selected layer in browser memory until the page is reloaded.

When either displayed graphic dimension is below 48 browser pixels, the canvas keeps only the bottom-right resize handle at the interaction-frame corner and expands the dashed drag area to at least 48 pixels per axis (bounded by the canvas). The image retains its actual size and position; numeric size fields remain available. The threshold follows browser preview size, including responsive resizing.
