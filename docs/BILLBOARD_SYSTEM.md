# Billboard System (v1.1)

Billboards are data-driven camera-facing cards that live in the scene and are
backed by portable project assets. Authoring, Inspector controls, commands,
scripting, Agent tools and MCP all share the command kernel and the existing
Material v2 rendering contract.

## Asset

A billboard document is a versioned RON or JSON file below the project assets
tree:

- Extension: `.rafbillboard`
- Default folder: `assets/billboards/`
- Bundled starter texture: `billboards/textures/soft.png`
- Hard document cap: 512 KiB; content-hashed with `fnv1a64` over canonical JSON.

`BillboardAsset` fields:

| Field | Default | Validity |
| :--- | :--- | :--- |
| `name` | `"Billboard"` | 1..=128 bytes |
| `texture` | required | project-relative image without traversal, no `embedded:` markers |
| `facing` | `camera_yaw` | `camera` (full plane faces camera) or `camera_yaw` (upright cylindrical) |
| `size` | `[1.0, 1.0]` | metres, finite, `(0, 1000]` |
| `pivot` | `[0.5, 0.0]` | normalized, `[0, 1]` each; bottom-center by default |
| `tint` | `[1, 1, 1, 1]` | linear RGBA, `[0, 1]` |
| `alpha_mode` | `mask` | `opaque`, `mask`, `blend` |
| `alpha_cutoff` | `0.5` | `[0, 1]` |
| `double_sided` | `true` | boolean |
| `lit` | `false` | boolean; unlit cards keep their texture color |
| `flip_x` / `flip_y` | `false` | mirror the card UVs |
| `atlas_columns` / `atlas_rows` | `1` | flipbook grid, `1..=64` |
| `atlas_fps` | `0` | `0` holds `atlas_frame`; otherwise `0..=120` |
| `atlas_loop` | `true` | loop or hold the last frame |
| `atlas_frame` | `0` | still or starting frame |
| `sorting_layer` / `sorting_order` | `0` | transparent draw order |
| `depth_test` / `depth_write` | `true` | depth participation |
| `casts_shadows` | `false` | opt-in card shadows |
| `content_hash` | derived | optional printable ASCII, refreshed on normalize |

The document wraps the asset with `format_version = 1` and optional authoring
metadata (`generator`, `notes`). Unknown versions, traversal paths and invalid
ranges are rejected without writing.

## Scene instance

`SceneNode.billboard` stores a `BillboardComponent`:

- `asset`: project-relative `.rafbillboard` path.
- `snapshot`: resolved `BillboardAsset`, kept in the scene so the renderer
  never reads project files in the frame path.
- `visible`: per-instance visibility; hiding never edits the shared asset.
- `tint`: multiplicative RGBA instance tint (white is identity).
- `frame`, `sorting_layer`, `sorting_order`: optional instance overrides.

The node primitive is not used for a billboard entity's presentation. The
billboard component owns the card mesh, material, size and pivot; the authored
node transform contributes world position and scale. Existing material-level
billboard modes (`MaterialBillboardMode`) and the `Sphere2D` disk remain
supported for backward compatibility.

## Rendering

Billboards reuse `ApiGraphicBasic` and Material v2:

- One shared unit quad on the XY plane (`geometry::primitives::billboard_quad`)
  is sized and oriented per job; no per-asset or per-frame mesh is generated.
- `BillboardAsset::to_material` produces the material row: base texture, linear
  albedo tint, alpha mode/cutoff, double-sided flag and facing. The renderer
  then uses the same texture ingress, retained scene packet, ordered alpha
  queue and CPU recovery path as every other material surface.
- `camera` aligns the card's full basis to the view direction; `camera_yaw`
  rotates around world Y and keeps the card upright.
- The asset pivot offsets the card around the authored node origin without
  moving gizmos, scripts or children.
- `lit = false` selects the unlit material pipeline; `lit = true` uses the same
  lighting, ambient and shadows as other lit materials.
- Selection outlines draw the billboard card perimeter through the shared
  cached overlay path.

Flipbook UVs, instance frame overrides, sorting layer/order and optional card
shadows are part of v1.1. Offscreen viewport capture prewarms scene textures
before the first frame so cards are not frozen on the ingress placeholder.
`depth_write = false` moves the card into the ordered transparent queue.
`depth_test = false` is stored and validated; mesh draws still participate in
the current depth pipeline until a product instance flag is added.

## Assets catalog and placement

- `.rafbillboard` is a real `AssetClass::Billboard` catalog class with a
  dedicated Assets filter, icon and generated thumbnail. The preview renders the
  resolved billboard in a temporary scene through ApiGraphicBasic.
- The Assets create menu offers **Create Billboard**: a popover creates
  `billboards/<name>.rafbillboard` from the selected project image or the
  bundled starter texture, without overwriting existing files.
- Double-clicking or dragging a billboard card stages the shared
  `authoring.asset` placement preview; commit is one history edit.
- Missing textures or documents produce a visible fallback and diagnostics in
  the Inspector; a broken document does not silently disappear.

## Commands

All commands are listed in `assets/commands/catalog.json`, documented in
`docs/COMMANDS.md` and shared by console, Agent, CLI and MCP:

```text
/billboard.create name=ShopSign texture=textures/sign.png facing=camera_yaw width=2 height=1
/billboard.update asset=billboards/ShopSign.rafbillboard facing=camera alpha_mode=blend
/billboard.attach asset=billboards/ShopSign.rafbillboard position=[0,0,4]
/billboard.detach target=ShopSign
```

- Document writes support non-mutating previews through the command gateway.
- Attach/detach go through the scene transaction path with real undo tokens;
  replacing a document requires `expected_revision` for attached clients.
- `billboard.attach` accepts `target`, `parent`, `position`, `name`,
  `visible` and `color_tint`.

## Inspector and scripting

- The Inspector shows a Billboard component section with the asset path,
  texture warning, size, pivot, tint, alpha mode/cutoff, facing and alpha-mode
  buttons, instance visibility, lit and double-sided toggles, remove action and
  a validated JSON editor for the full `BillboardComponent`.
- Facing, alpha mode, lit and double-sided edits write through to the shared
  `.rafbillboard` document and propagate the new snapshot to every scene
  instance referencing that asset.
- The Add Component picker lists project `.rafbillboard` assets.
- Rhai exposes `billboard_set_visible`, `billboard_set_tint`,
  `billboard_set_frame`, `billboard_clear_frame`, `billboard_set_sorting`,
  `billboard_set_texture`, the `billboard::` module equivalents, and
  `get_property`/`set_property` keys `billboard.visible`, `billboard.tint`,
  `billboard.frame`, `billboard.sorting_layer` and `billboard.sorting_order`.

## Verification boundary

The v1 contract is covered by unit tests for asset validation/document IO,
catalog classification, command preview/commit, renderer billboard geometry,
Inspector surface presence and Rhai bindings. Real visual capture and
performance measurement remain separate evidence gates.
