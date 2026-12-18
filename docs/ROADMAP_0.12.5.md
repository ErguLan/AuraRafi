# Roadmap 0.12.5 — Render, vidrio y personajes

Estado: **propuesta de trabajo**, no implementación cerrada. Este documento
corrige la deuda de documentación que describía como “future” cosas que ya
existen y separa lo que sí falta del renderer actual.

## Verdad actual (leída del código, dic 2026)

- **Material v2** ya tiene base color, normal, metallic-roughness, emissive y
  occlusion; `Opaque`, `Mask` y `Blend` son estados distintos. `SurfaceStyle`
  ahora también autora `alpha_mode` y `alpha_cutoff` para el fallback sin
  `MaterialAsset`.
- **Skinning esquelético** existe en CPU: `SkinBinding`, `SkinMesh`,
  `SceneRenderer` y `SkinCache`, con hasta 256 joints. El caché práctico es de
  8 modelos fuente y 16 poses.
- **Animación por rigs** (`AnimationRig`) e **IK** ya existen; no son el mismo
  sistema que el skinning de mallas.
- **El renderer no promete** un stack PBR/IBL/GI/SSAO/reflejos/refracción/HDR
  post completo. Hay luces, sombras, tonemap y materiales con slots; no hay
  GGX/IBL global, GI, SSAO, volumétricos ni post HDR completo.
- **UI/PNG**: las imágenes UI con alpha funcionan; el alpha 3D de primitivas se
  resolvió por `SurfaceStyle`. Queda verificar el pipeline PNG a fondo:
  sRGB/linear, premultiplicado, mipmaps y filtrado en la ruta AGB.
- **Escalabilidad**: el incidente de congelamiento con muchas texturas/draw
  calls no está root-caused. No se debe partir la tienda estática hasta tener
  un stress test reproducible y un presupuesto de materiales/draws.

## Orden propuesto

### 0.12.5-alpha — Materiales y alpha correctos

Objetivo: que un material/PNG con transparencia se vea igual en UI, primitiva,
GLB y runtime, sin degradar el resto.

- Cerrar el authoring de `SurfaceStyle.alpha_mode/alpha_cutoff` en editor,
  comandos, MCP y agente nativo.
- Verificar `Blend`/`Mask` en la cola opaca/transparente, cutoff, sorting y
  depth write.
- Auditar PNG: decode RGBA8, color space, premultiplicado, mipmaps, filtrado y
  presupuesto de texturas. Añadir una escena mínima de regresión.
- Corregir el desajuste detectado en AGB: el muestreo CPU convierte sRGB antes
  del filtrado, el shader GPU filtra antes de convertir y pide LOD 0 aunque la
  textura tenga mipmaps. Verificar también el premultiplicado en Blend.
- No tocar todavía PBR: primero transparencia correcta y determinista.

**Aceptación:** plano con PNG transparente, cubo Mask y GLB Blend se ven
correctos en Play y en captura headless; sin cambios en el aspecto de materiales
opacos.

### 0.12.5-beta — PBR/IBL base

Objetivo: materiales metálicos/rugosos y luz de entorno creíbles sin reescribir
todo el renderer.

- BRDF GGX para base color, roughness, metallic y normal map.
- IBL con sky/probe; exposición y tonemap consistentes.
- Fallback explícito cuando no hay probe o material completo.
- Medir el costo por frame y el presupuesto de texturas; no degradar en silencio.

**Aceptación:** escena de calibración con metal, plástico, madera y piso; misma
cámara/calidad que el editor; evidencia p50/p95/p99 y captura antes/después.

### 0.12.5-rc — Vidrio, interiores y post

Objetivo: resolver el aspecto “plástico/tinte” del vidrio y la luz plana de
Bodega Aurora.

- Transmisión/refracción y reflejos para vidrio; espesor, IOR y tint acotados.
- Lightmaps o probes interiores; SSAO/contact shadows; luces agrupadas.
- Post HDR: bloom, color grading y antialiasing según presupuesto.
- Fallback a alpha tint cuando la GPU/calidad no soporte transmisión.

**Aceptación:** fachada y entrada de Bodega Aurora con vidrio legible, interior
con profundidad, sin el velo cian; capturas y frame time en la escena real.

### Track paralelo — Personajes

El skinning CPU existe, pero no es un pipeline AAA de personajes.

- Skin import completo con materiales/texturas (hoy `place_rig` asigna mesh y
  binding, pero no transfiere materiales/texturas del GLTF).
- GPU skinning o instancing de piel para muchas poses; hoy el caché es 8
  modelos/16 poses.
- Animation graph, blend trees, root motion, IK de dos huesos/FABRIK y facial.
- LOD de personaje: skin completo cerca, rig de primitivas/billboard nativo
  lejos. El rig de primitivas del juego es el fallback actual.

**Aceptación:** 25 NPC en la tienda al frame budget objetivo; sin thrash de
SkinCache; transición de LOD sin popping grave.

## Dependencias

1. Alpha/material y PNG primero: sin eso, PBR y vidrio heredan artefactos.
2. PBR/IBL antes de vidrio: la refracción necesita un entorno y un tonemap
   estables.
3. Luces/GI antes de post: el bloom no arregla una iluminación plana.
4. Escalabilidad antes de partir la tienda estática o multiplicar props.
5. Personajes en paralelo, pero el LOD/instancing depende de escalabilidad.

## No objetivos de esta pasada

- No partir la tienda estática ni rehacer el atlas.
- No añadir PBR/IBL/GI/refracción/post en 0.12.4.
- No sustituir el renderer ni crear un segundo camino de presentación.
- No degradar calidad de forma silenciosa para mejorar una métrica.

## Evidencia obligatoria

- Capturas reales antes/después, no sólo receipts.
- `raf perf`/benchmark con la misma escena, calidad y target FPS.
- p50/p95/p99, CPU/GPU, draw calls, uploads, rebuilds de escena/UI.
- Prueba de regresión de alpha y de skin cache.
- Reporte explícito de lo que quedó fuera y por qué.
