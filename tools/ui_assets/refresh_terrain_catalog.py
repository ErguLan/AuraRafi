"""Refresh the terrain command catalog entries with the real brush parameters.

The catalog is the contract surface for the Console, the CLI and the Agent. It
is rewritten in its compact one-command-per-line layout so the file stays
diff-friendly.

    python tools/ui_assets/refresh_terrain_catalog.py
"""

from __future__ import annotations

import json
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
CATALOG = ROOT / "assets" / "commands" / "catalog.json"
LOCALES = ROOT / "crates" / "raf_core" / "locales"


def parameter(name: str, kind: str, required: bool, key: str) -> dict:
    return {
        "name": name,
        "kind": kind,
        "required": required,
        "description_key": key,
    }


SCULPT_PARAMETERS = [
    ("path", "string", True, "commands.terrain.path"),
    ("mode", "string", False, "commands.terrain.mode"),
    ("x", "number", True, "commands.terrain.x"),
    ("z", "number", True, "commands.terrain.z"),
    ("radius", "number", True, "commands.terrain.radius"),
    ("strength", "number", False, "commands.terrain.strength"),
    ("amplitude", "number", False, "commands.terrain.amplitude"),
    ("frequency", "number", False, "commands.terrain.frequency"),
    ("noise_seed", "integer", False, "commands.terrain.noise_seed"),
    ("step", "number", False, "commands.terrain.step"),
    ("target_height", "number", False, "commands.terrain.target_height"),
    ("falloff", "string", False, "commands.terrain.falloff"),
    ("symmetry", "string", False, "commands.terrain.symmetry"),
    ("spacing", "number", False, "commands.terrain.spacing"),
    ("snap", "number", False, "commands.terrain.snap"),
    ("preset", "string", False, "commands.terrain.preset"),
    ("samples", "json", False, "commands.terrain.samples"),
    ("stroke_id", "string", False, "commands.terrain.stroke_id"),
    ("region", "string", False, "commands.terrain.region"),
    ("lod", "integer", False, "commands.terrain.lod"),
    ("max_pages", "integer", False, "commands.terrain.max_pages"),
    ("dry_run", "bool", False, "commands.terrain.dry_run"),
]

PAINT_PARAMETERS = [
    ("path", "string", True, "commands.terrain.path"),
    ("x", "number", False, "commands.terrain.x"),
    ("z", "number", False, "commands.terrain.z"),
    ("radius", "number", False, "commands.terrain.radius"),
    ("region", "string", False, "commands.terrain.region"),
    ("fill", "bool", False, "commands.terrain.fill"),
    ("layer", "integer", False, "commands.terrain.layer"),
    ("strength", "number", False, "commands.terrain.strength"),
    ("lod", "integer", False, "commands.terrain.lod"),
    ("max_pages", "integer", False, "commands.terrain.max_pages"),
    ("dry_run", "bool", False, "commands.terrain.dry_run"),
]

PREVIEW_PARAMETERS = [
    ("preset", "string", False, "commands.terrain.preset"),
    ("size", "integer", False, "commands.terrain.preview_size"),
]

LOCALE = {
    "en": {
        "commands.terrain.amplitude": "Noise amplitude in meters.",
        "commands.terrain.frequency": "Noise frequency in cycles per meter.",
        "commands.terrain.noise_seed": "Seed of the noise field; the same seed repeats the same detail.",
        "commands.terrain.step": "Terrace step in meters.",
        "commands.terrain.target_height": "Height the flatten brush pulls the surface toward.",
        "commands.terrain.falloff": "Brush falloff curve: linear, smooth, sharp or custom.",
        "commands.terrain.symmetry": "Brush symmetry planes: none, x, z or both.",
        "commands.terrain.spacing": "Distance between the stamps of one stroke, in meters.",
        "commands.terrain.snap": "Grid step used to snap the stamp centers, in meters.",
        "commands.terrain.samples": "Stroke samples: an array of {x, z, radius, strength} stamps.",
        "commands.terrain.stroke_id": "Stable identifier of one stroke, used to group its history entry.",
        "commands.terrain.region": "Terrain region reference, by UUID or name.",
        "commands.terrain.fill": "Fills the region or the brush radius instead of stamping one dab.",
    },
    "es": {
        "commands.terrain.amplitude": "Amplitud del ruido en metros.",
        "commands.terrain.frequency": "Frecuencia del ruido en ciclos por metro.",
        "commands.terrain.noise_seed": "Semilla del campo de ruido; la misma semilla repite el mismo detalle.",
        "commands.terrain.step": "Paso de terraza en metros.",
        "commands.terrain.target_height": "Altura hacia la que el pincel de aplanado lleva la superficie.",
        "commands.terrain.falloff": "Curva de caída del pincel: linear, smooth, sharp o custom.",
        "commands.terrain.symmetry": "Planos de simetría del pincel: none, x, z o both.",
        "commands.terrain.spacing": "Distancia entre las marcas de un trazo, en metros.",
        "commands.terrain.snap": "Paso de cuadrícula usado para ajustar los centros, en metros.",
        "commands.terrain.samples": "Muestras del trazo: un array de {x, z, radius, strength}.",
        "commands.terrain.stroke_id": "Identificador estable de un trazo, usado para agrupar su historial.",
        "commands.terrain.region": "Referencia de región de terreno, por UUID o nombre.",
        "commands.terrain.fill": "Rellena la región o el radio del pincel en vez de marcar un solo dab.",
    },
}


def refresh_catalog() -> int:
    catalog = json.loads(CATALOG.read_text(encoding="utf-8"))
    plan = {
        "terrain.sculpt": SCULPT_PARAMETERS,
        "terrain.paint": PAINT_PARAMETERS,
        "terrain.brush_preview": PREVIEW_PARAMETERS,
    }
    changed = 0
    for command in catalog["commands"]:
        parameters = plan.get(command["name"])
        if parameters is None:
            continue
        wanted = [parameter(*entry) for entry in parameters]
        if command["parameters"] != wanted:
            command["parameters"] = wanted
            changed += 1
    lines = [
        "    " + json.dumps(entry, ensure_ascii=False, separators=(",", ":"))
        for entry in catalog["commands"]
    ]
    body = '{\n  "version": %d,\n  "commands": [\n' % catalog["version"]
    body += ",\n".join(lines)
    body += "\n  ]\n}\n"
    json.loads(body)
    CATALOG.write_text(body, encoding="utf-8")
    return changed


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
    print(f"catalog: {refresh_catalog()} command(s) refreshed")
    for language, entries in LOCALE.items():
        print(f"{language}: {add_locale(language, entries)} new key(s)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
