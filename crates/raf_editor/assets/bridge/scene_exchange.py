"""Static scene exchange. Reads the source and writes only the requested new GLB."""
import argparse
import os
import sys
from pathlib import Path
import bpy


def exchange(source, output):
    source, output = Path(source).resolve(strict=True), Path(output).resolve()
    if output.exists() or output.suffix.lower() != ".glb":
        raise RuntimeError("model.source.output_exists")
    bpy.context.preferences.filepaths.use_scripts_auto_execute = False
    suffix = source.suffix.lower()
    if suffix == ".blend":
        options = {"filepath": str(source), "load_ui": False}
        if "use_scripts" in bpy.ops.wm.open_mainfile.get_rna_type().properties:
            options["use_scripts"] = False
        if "FINISHED" not in bpy.ops.wm.open_mainfile(**options):
            raise RuntimeError("model.source.load_failed")
    else:
        bpy.ops.wm.read_factory_settings(use_empty=True)
        operators = {
            ".gltf": bpy.ops.import_scene.gltf, ".glb": bpy.ops.import_scene.gltf,
            ".fbx": bpy.ops.import_scene.fbx, ".obj": bpy.ops.wm.obj_import,
            ".stl": bpy.ops.wm.stl_import, ".ply": bpy.ops.wm.ply_import,
            ".usd": bpy.ops.wm.usd_import, ".usda": bpy.ops.wm.usd_import,
            ".usdc": bpy.ops.wm.usd_import,
        }
        operator = operators.get(suffix)
        if operator is None:
            raise RuntimeError("model.source.format_unsupported")
        if "FINISHED" not in operator(filepath=str(source)):
            raise RuntimeError("model.source.load_failed")
    if not any(obj.type == "MESH" for obj in bpy.context.scene.objects):
        raise RuntimeError("model.source.no_meshes")
    temporary = output.with_name(output.stem + ".exchange.glb")
    if temporary.exists():
        raise RuntimeError("model.source.output_exists")
    try:
        options = dict(filepath=str(temporary), export_format="GLB", export_yup=True,
                       export_materials="EXPORT", export_texcoords=True, export_normals=True,
                       export_apply=True, export_animations=False, export_skins=False,
                       export_morph=False, export_extras=True, use_selection=False)
        supported = bpy.ops.export_scene.gltf.get_rna_type().properties
        bpy.ops.export_scene.gltf(**{key: value for key, value in options.items() if key in supported})
        with temporary.open("rb") as reader, output.open("xb") as writer:
            while chunk := reader.read(1024 * 1024):
                writer.write(chunk)
                if writer.tell() > 64 * 1024 * 1024:
                    raise RuntimeError("model.source.byte_budget")
            writer.flush()
            os.fsync(writer.fileno())
    except Exception:
        # Only a file created by this invocation may be removed.
        if "writer" in locals() and output.exists():
            output.unlink()
        raise
    finally:
        if temporary.exists():
            temporary.unlink()


if __name__ == "__main__":
    arguments = sys.argv[sys.argv.index("--") + 1:]
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", required=True)
    parser.add_argument("--output", required=True)
    args = parser.parse_args(arguments)
    exchange(args.source, args.output)
