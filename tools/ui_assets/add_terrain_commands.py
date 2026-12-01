"""Register the Terrain workspace commands in the command catalog.

The catalog is edited textually so its one-line-per-command layout stays
exactly as it is. Run from the repository root:

    python tools/ui_assets/add_terrain_commands.py
"""

from __future__ import annotations

import json
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
CATALOG = ROOT / "assets" / "commands" / "catalog.json"
LOCALES = ROOT / "crates" / "raf_core" / "locales"


def param(name: str, kind: str, required: bool, key: str) -> str:
    return (
        '{"name":'
        + json.dumps(name)
        + ',"kind":'
        + json.dumps(kind)
        + ',"required":'
        + ("true" if required else "false")
        + ',"description_key":'
        + json.dumps(key)
        + "}"
    )


COMMANDS = [
    (
        "terrain.root.remove",
        "commands.terrain.root_remove.desc",
        [
            param("path", "string", False, "commands.terrain.path"),
            param("confirm", "bool", True, "commands.terrain.confirm"),
            param("confirm_name", "string", True, "commands.terrain.confirm_name"),
            param("dry_run", "bool", False, "commands.terrain.dry_run"),
        ],
        [
            "/terrain.root.remove path=terrain/hills.rterrain confirm=true confirm_name=Terrain",
        ],
    ),
    (
        "terrain.region.create",
        "commands.terrain.region_create.desc",
        [
            param("path", "string", False, "commands.terrain.path"),
            param("name", "string", False, "commands.terrain.region_name"),
            param("bounds", "json", True, "commands.terrain.bounds"),
            param("dry_run", "bool", False, "commands.terrain.dry_run"),
        ],
        ["/terrain.region.create name=Valley bounds=[0,0,64,64]"],
    ),
    (
        "terrain.region.split",
        "commands.terrain.region_split.desc",
        [
            param("path", "string", False, "commands.terrain.path"),
            param("region", "string", False, "commands.terrain.region"),
            param("at", "number", False, "commands.terrain.at"),
            param("dry_run", "bool", False, "commands.terrain.dry_run"),
        ],
        ["/terrain.region.split region=Valley at=32"],
    ),
    (
        "terrain.region.merge",
        "commands.terrain.region_merge.desc",
        [
            param("path", "string", False, "commands.terrain.path"),
            param("region", "string", False, "commands.terrain.region"),
            param("sources", "json", True, "commands.terrain.sources"),
            param("dry_run", "bool", False, "commands.terrain.dry_run"),
        ],
        ['/terrain.region.merge region=Valley sources=["Ridge"]'],
    ),
    (
        "terrain.region.resize",
        "commands.terrain.region_resize.desc",
        [
            param("path", "string", False, "commands.terrain.path"),
            param("region", "string", False, "commands.terrain.region"),
            param("bounds", "json", True, "commands.terrain.bounds"),
            param("dry_run", "bool", False, "commands.terrain.dry_run"),
        ],
        ["/terrain.region.resize region=Valley bounds=[0,0,96,96]"],
    ),
    (
        "terrain.region.move",
        "commands.terrain.region_move.desc",
        [
            param("path", "string", False, "commands.terrain.path"),
            param("region", "string", False, "commands.terrain.region"),
            param("dx", "number", False, "commands.terrain.dx"),
            param("dz", "number", False, "commands.terrain.dz"),
            param("dry_run", "bool", False, "commands.terrain.dry_run"),
        ],
        ["/terrain.region.move region=Valley dx=8 dz=0"],
    ),
    (
        "terrain.brush_preview",
        "commands.terrain.brush_preview.desc",
        [
            param("preset", "string", False, "commands.terrain.preset"),
            param("size", "integer", False, "commands.terrain.preview_size"),
        ],
        ["/terrain.brush_preview", "/terrain.brush_preview preset=mountain size=192"],
    ),
]


LOCALE = {
    "en": {
        "commands.terrain.root_remove.desc": "Remove the Terrain Root and its region nodes from the world. The .rterrain asset is preserved and the action can be undone.",
        "commands.terrain.region_create.desc": "Create a logical terrain region from explicit bounds.",
        "commands.terrain.region_split.desc": "Split a terrain region at a coordinate, keeping the shared pages.",
        "commands.terrain.region_merge.desc": "Merge terrain regions into one region, keeping the shared pages.",
        "commands.terrain.region_resize.desc": "Resize a terrain region to new bounds.",
        "commands.terrain.region_move.desc": "Move a terrain region by an offset.",
        "commands.terrain.brush_preview.desc": "Render the shaded-relief preview of a terrain brush preset.",
        "commands.terrain.confirm": "Confirms a destructive terrain operation.",
        "commands.terrain.confirm_name": "Name typed by the author to confirm the operation.",
        "commands.terrain.region": "Terrain region reference, by UUID or name.",
        "commands.terrain.region_name": "Name of the created terrain region.",
        "commands.terrain.bounds": "Region bounds as [min_x, min_z, max_x, max_z] in meters.",
        "commands.terrain.sources": "Regions merged into the target region.",
        "commands.terrain.at": "Coordinate of the split, in meters.",
        "commands.terrain.dx": "Horizontal offset in meters.",
        "commands.terrain.dz": "Depth offset in meters.",
        "commands.terrain.preset": "Terrain brush preset id.",
        "commands.terrain.preview_size": "Preview edge in pixels.",
    },
    "es": {
        "commands.terrain.root_remove.desc": "Quita la raíz del terreno y sus nodos de región del mundo. El asset .rterrain se conserva y la acción se puede deshacer.",
        "commands.terrain.region_create.desc": "Crea una región lógica de terreno a partir de límites explícitos.",
        "commands.terrain.region_split.desc": "Divide una región de terreno en una coordenada, conservando las páginas compartidas.",
        "commands.terrain.region_merge.desc": "Fusiona regiones de terreno en una, conservando las páginas compartidas.",
        "commands.terrain.region_resize.desc": "Redimensiona una región de terreno a nuevos límites.",
        "commands.terrain.region_move.desc": "Mueve una región de terreno un desplazamiento.",
        "commands.terrain.brush_preview.desc": "Renderiza la vista en relieve sombreado de un preajuste de pincel de terreno.",
        "commands.terrain.confirm": "Confirma una operación de terreno destructiva.",
        "commands.terrain.confirm_name": "Nombre que escribe el autor para confirmar la operación.",
        "commands.terrain.region": "Referencia de región de terreno, por UUID o nombre.",
        "commands.terrain.region_name": "Nombre de la región de terreno creada.",
        "commands.terrain.bounds": "Límites de la región como [min_x, min_z, max_x, max_z] en metros.",
        "commands.terrain.sources": "Regiones que se fusionan en la región destino.",
        "commands.terrain.at": "Coordenada de la división, en metros.",
        "commands.terrain.dx": "Desplazamiento horizontal en metros.",
        "commands.terrain.dz": "Desplazamiento en profundidad en metros.",
        "commands.terrain.preset": "Id del preajuste de pincel de terreno.",
        "commands.terrain.preview_size": "Lado de la vista previa en píxeles.",
    },
}


def add_catalog() -> int:
    text = CATALOG.read_text(encoding="utf-8")
    catalog = json.loads(text)
    existing = {command["name"] for command in catalog["commands"]}
    lines = []
    for name, description_key, parameters, examples in COMMANDS:
        if name in existing:
            continue
        payload = {
            "name": name,
            "aliases": [],
            "domain": "game",
            "category": "terrain",
            "description_key": description_key,
            "parameters": json.loads("[" + ",".join(parameters) + "]"),
            "examples": examples,
        }
        lines.append("    " + json.dumps(payload, ensure_ascii=False, separators=(",", ":")) + ",")
        catalog["commands"].append(payload)
    if not lines:
        return 0
    marker = '    {"name":"terrain.debug"'
    index = text.find(marker)
    if index < 0:
        raise SystemExit("terrain.debug entry not found")
    line_end = text.find("\n", index)
    body = text[: line_end + 1] + "\n".join(lines) + "\n" + text[line_end + 1 :]
    json.loads(body)
    CATALOG.write_text(body, encoding="utf-8")
    return len(lines)


def add_locale(language: str, entries: dict[str, str]) -> int:
    path = LOCALES / f"{language}.json"
    text = path.read_text(encoding="utf-8")
    catalog = json.loads(text)
    lines = []
    for key, value in entries.items():
        if key in catalog:
            continue
        lines.append(
            f'  {json.dumps(key, ensure_ascii=False)}: {json.dumps(value, ensure_ascii=False)}'
        )
        catalog[key] = value
    if not lines:
        return 0
    closing = text.rfind("}")
    head = text[:closing].rstrip().rstrip(",")
    body = head + ",\n" + ",\n".join(lines) + "\n}\n"
    json.loads(body)
    path.write_text(body, encoding="utf-8")
    return len(lines)


def main() -> int:
    print(f"catalog: {add_catalog()} new command(s)")
    for language, entries in LOCALE.items():
        print(f"{language}: {add_locale(language, entries)} new key(s)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
