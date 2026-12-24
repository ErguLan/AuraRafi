# Calidad gráfica de AuraRafi

## Inicio rápido

Al abrir por primera vez un Game nuevo, el panel del viewport ofrece **Gráficos**.
La opción inicial **Sin cambios** conserva los ajustes de la escena. Las tres
muestras representan el cenit, el horizonte y el sol de cada estilo. Son colores
de autoría, previos a iluminación y exposición.

Elige el estilo y luego **Calidad**. Al aplicar, el editor prepara el entorno y
los objetos del asistente en la misma copia del documento. Una sola entrada
de historial permite deshacer el cambio de escena. Si desmarcas todos los
objetos, puedes aplicar solo gráficos. Esa ruta no crea prefabs ni escribe
los ajustes de interacción. Cancelar el asistente conserva la escena original.
Guarda la escena para que el player reciba el mismo entorno.

| Calidad inicial | Sombra solar | Trabajo adicional solicitado |
| --- | --- | --- |
| Ligera | 256, sin filtro suave | Sin nubes, bloom, filtro de bordes, cascada adicional ni historial |
| Equilibrada | 512 | Efectos espaciales del estilo elegido |
| Alta | 1024 | Segunda cascada cercana si hay soporte y memoria |
| Ultra | 1024 | Como Alta, con reconstrucción temporal y efectos por estilo |

Ultra pide exposición adaptativa para Realista, Arquitectura, Interior comercial
y Cine. En Ultra, Realista, Urbano, Interior comercial, Arquitectura, Natural
y Cine piden oclusión y rebote en pantalla. Hora dorada y Terror piden oclusión
y niebla. Cine y Natural también piden niebla. Las tres casillas se pueden
cambiar de forma independiente en Iluminación → Tecnologías. Los perfiles son
ajustes iniciales editables. No modifican el límite de FPS, el presupuesto de
la aplicación, la resolución del viewport ni el estilo de RafUI.

## Escenas existentes y agentes

La sección Tecnologías del panel de iluminación usa el catálogo de
`crates/raf_core/src/environment/presets.json`. Los 13 estilos del asistente
se suman a los seis ambientes previos. Los comandos de lectura devuelven las
claves disponibles, el parche y los valores resultantes sin cambiar el documento.

```text
/lighting.inspect preset=vivid
/lighting.inspect preset=commercial_interior
/lighting.set preset=commercial_interior
/lighting.set patch='{"technology":"optimized_improved","sky_reflections":true,"thin_glass":true,"ssao":true,"screen_gi":true,"volumetric_fog":false}'
/game.light action=create name=Lamp kind=point casts_shadows=true range=8
/game.light action=update target=Lamp casts_shadows=false
/lighting.set patch='{"ssao":false,"screen_gi":false,"volumetric_fog":false,"shadows.resolution":256,"near_cascade":false,"temporal":false,"auto_exposure":false,"sky.cloud_cover":0,"edge_filter":false,"bloom":0}'
```

Los estilos de Inicio rápido eligen un sol manual y suspenden el ciclo horario.
Para preservar un ciclo propio, inspecciona el parche y aplica únicamente los
campos deseados. Un agente adjunto debe usar la revisión actual y la vista
previa del gateway antes de mutar una escena.

## Alcance y costos

- La escena HDR lineal recibe el ajuste de color antes de la interfaz. La
  salida de pantalla sigue siendo SDR. El filtro de bordes se integra en la
  resolución HDR de Vulkan y DX12. El bloom local añade ocho muestras solo
  cuando se solicita. La ruta CPU aplica el ajuste de color por píxel y omite
  los efectos de vecindad de GPU.
- El material iluminado mejorado usa GGX, Smith y Fresnel para el sol y
  para luces puntuales y focos, incluidas las luces agrupadas. La geometría
  simple sin material conserva la ruta rápida por vértice. Las texturas de
  material aprovechan las derivadas para elegir mip cuando hay cadena de mip.
  La vista de estudio del inspector muestra factores sobre esfera y cubo.
- Los reflejos ambientales combinan cielo, suelo y la banda baja de probes
  locales. El modo de vidrio fino usa refracción del entorno para materiales
  iluminados Blend con rugosidad menor a 0.3 y metalicidad menor a 0.1. La
  escena detrás del cristal se compone por alfa. No hay rayos de transmisión
  a través del espesor. Con horneado y espacio libre en el volumen de probes,
  la reflexión y refracción reciben una imagen local prefiltrada.
- El atlas dinámico de 1024 × 1024 admite cuatro focos o una luz puntual.
  Esta última usa cuatro proyecciones de 144° orientadas como un tetraedro.
  Una puntual necesita el primer lugar por influencia para recibir el atlas.
  Las demás luces siguen iluminando. El límite de alcance para participar es
  256 metros. La propiedad de luz es `casts_shadows`, apagada por defecto.
- La resolución HDR de Vulkan usa la profundidad de la escena antes de
  superponer RafUI. `ssao` y `screen_gi` comparten la reconstrucción de normal
  y ocho muestras vecinas. El rebote solo conoce las superficies visibles.
  `volumetric_fog` integra seis segmentos por rayo hasta la primera superficie
  opaca y estima visibilidad solar con la profundidad visible. Puede perder
  oclusores fuera de cámara. Estos efectos permiten desactivar el historial.
  En ese caso se enlaza un buffer mínimo de 16 bytes sin escribir imágenes.
  `FrameMetrics.screen_lighting` identifica el modo y `screen_lighting_denied`
  indica que la ruta de producto no pudo admitirlo.
- La segunda cascada de Vulkan añade un mapa de profundidad de igual lado.
  Se reutiliza mientras no cambien proyección, región cercana y casters. El
  historial temporal usa dos bancos de color RGBM y profundidad con un tope
  de 64 MiB. El costo de los bancos es `16 * ancho * alto + 16` bytes, más
  288 bytes de parámetros. La medición usa 48 puntos del viewport sin lectura
  de vuelta a CPU. Se invalidan muestras por profundidad y cambio de viewport.
  La reproyección usa la cámara. Los objetos en movimiento aún pueden dejar
  rastros. Consultar `FrameMetrics.temporal_denied` y `cascade_denied` para
  distinguir lo solicitado de lo admitido.
- La oclusión conservadora considera triángulos opacos de doble cara en
  paquetes densos de Vulkan. Al modificar geometría, descarta los oclusores.
- Las partículas admiten iluminación y desvanecimiento cerca de cámara.
  La simulación permanece en CPU.
- La calidad de RafUI en Ajustes se guarda en la aplicación. Eficiente prefiere
  superficies opacas. Equilibrada conserva la densidad física y Precisión
  eleva la densidad hasta 1.5 veces con un límite de 2 para el incremento.
  El HUD del proyecto conserva sus medidas.

## Grupos de detalle

Un grupo estático puede tener un padre vacío con la variable numérica
`hlod_distance` en unidades del mundo y varios hijos hoja. Marca exactamente
un hijo con `hlod_proxy=true` de tipo booleano. Usa una primitiva o malla
editable simplificada, visible y sin referencias externas. Coloca el pivote
del padre cerca del centro del conjunto. Evita mezclar personajes o impostores
de cámara en el grupo.

En detalle adaptativo o eficiente se sustituye el conjunto al superar la
distancia y se recupera el detalle por debajo del 90 %. La selección del grupo,
la edición de un hijo y el nivel detallado mantienen la geometría original.
Las sombras usan el detalle original. El proxy solo debe tener representación
visual, sin colisiones, lógica ni luces. El sistema no genera proxies ni
sustituye la física del grupo.

## Iluminación horneada

```text
/lighting.bake path=lightmaps/level.raflight.ron quality=medium dry_run=true
```

El nivel bajo omite rebotes. Medio y alto usan 8 y 32 muestras para un rebote
difuso. Se puede especificar `bounce_rays` de 0 a 128. Los probes conservan
transferencia de color del cielo para adaptar el rebote al ambiente. Hay que
volver a hornear tras cambiar geometría o luces estáticas. El campo nuevo usa
tres bytes reservados del registro.

Cuando hay rebotes y presupuesto para 3072 rayos adicionales, el horneado
elige el probe válido más cercano al centro de la región. Captura seis caras
de 16 × 16, filtra con GGX a 8 × 8 y 4 × 4 e incluye la visibilidad del cielo.
Los 2017 vectores ocupan 32 272 bytes de la capacidad reservada para probes.
El shader corrige la perspectiva con la caja de la región, mezcla niveles según
rugosidad y usa el cielo actual para las direcciones abiertas. Un volumen lleno
conserva los coeficientes difusos y el reflejo ambiental básico. Los horneados
previos siguen siendo legibles. Para producir la imagen local hay que volver
a hornear. Los objetos dinámicos no aparecen en esa captura.

`hardware_rays=true` solicita consultas de rayos de Vulkan para visibilidad
del cielo en probes durante el horneado. El trabajo crea su propio dispositivo,
con lotes de hasta 16 384 rayos y un límite de un millón de triángulos. Requiere
soporte de consultas y estructuras de aceleración. La ruta normal sigue en CPU.
La opción no activa ray tracing interactivo.

## Verificación

La comparación de rendimiento requiere el mismo proyecto, cámara, resolución,
perfil, dispositivo y secuencia de entrada. Registrar p95 y p99 de tiempo de
frame, memoria de targets, bytes subidos y llamadas de dibujo. Comparar por
separado arranque, cámara, edición e inactividad. Una captura nativa comprueba
píxeles. Su duración incluye sincronización y copia y no representa FPS.

### Medición aislada de GPU

Para repetir el recorrido usa `cargo run -p raf_agb --features vulkan --example quality_cost`.
El ejemplo conserva la misma geometría y el mismo movimiento de cámara, descarta
16 frames de calentamiento por variante y ordena 64 muestras de timestamp GPU.
Usa el presupuesto de memoria Potato y el destino de captura de Vulkan.

| Variante acumulada, 1280 × 720 | p50 GPU | p95 GPU | p99 GPU | Historial |
| --- | ---: | ---: | ---: | ---: |
| Base HDR | 0.941 ms | 1.174 ms | 1.344 ms | 0 |
| Color cinematográfico sin bloom | 1.115 ms | 1.328 ms | 1.465 ms | 0 |
| Color y filtro espacial | 1.447 ms | 1.798 ms | 1.996 ms | 0 |
| Ambos más temporal y exposición adaptativa | 2.383 ms | 2.684 ms | 2.870 ms | 14 745 616 bytes |
| Base HDR repetida | 0.946 ms | 1.238 ms | 1.418 ms | 0 |

Una ejecución en Intel UHD Graphics con el editor en compilación. Se reutilizó
la biblioteca dev de AGB mediante rustc. Las cifras describen el costo de estas
variantes en la escena de prueba. La base es el mismo código con efectos
apagados. No es una comparación entre versiones, una medición del juego ni un
compromiso de tiempo de frame para equipos diferentes.
