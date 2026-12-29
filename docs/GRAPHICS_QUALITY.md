# Calidad gráfica de AuraRafi

## Inicio rápido

En un Game nuevo, abre **Inicio rápido → Gráficos**. En una escena existente,
usa **Iluminación → Tecnologías → Estudio gráfico**. Al entrar se conserva el
entorno actual. Seleccionar una miniatura actualiza el viewport y mantiene
abierta la galería. La barra de desplazamiento permite recorrer los 22 estilos.
Las miniaturas ilustran cielo, luz y color en una composición común de 112 × 56.
Se crean bajo demanda en la caché de RafUI. La escena se evalúa en el viewport.

- **Estilos** combina cada estilo con la calidad elegida. Cambiar de estilo
  reemplaza los ajustes manuales del entorno. Cambiar de calidad restablece
  los efectos ligados al perfil. Los controles de calidad afectan a la escena.
- **Luz** permite conservar la hora y dirección originales, ajustar el sol y
  sus sombras o añadir luces alrededor de la selección o el origen. La primera
  luz añadida puede pedir sombra propia.
- **Efectos** ajusta exposición, color, suavizado, oclusión, rebote, niebla y
  reflejos. El panel indica si el compositor informa de un límite y muestra
  el tiempo de GPU cuando hay datos.
- **Material** edita la primera malla o primitiva seleccionada al abrir si
  tiene material local o usa color de nodo. Los documentos vinculados se
  conservan. Para previsualizar luces añadidas o materiales se usa una copia
  temporal de la escena. Cambiar solo el entorno usa el viewport directamente.

Mantén **Comparar** para ver el original. **Restaurar** descarta los cambios
de la sesión sin cerrar. **Esc** o la cruz descartan y salen. **Listo** registra
los cambios juntos en el historial. Aplicar después la configuración de juego
de Inicio rápido es una operación independiente. Guarda la escena para que el
player reciba los cambios.

| Calidad inicial | Sombra solar | Trabajo adicional solicitado |
| --- | --- | --- |
| Ligera | 256, sin filtro suave | Sin nubes, bloom, filtro de bordes, cascada adicional ni historial |
| Equilibrada | 512 | Efectos espaciales del estilo elegido |
| Alta | 1024 | Segunda cascada cercana si hay soporte y memoria |
| Ultra | 1024 | Como Alta, con reconstrucción temporal y efectos por estilo |

Ultra pide exposición adaptativa para Realista, Arquitectura, Interior comercial
y Cine. En Ultra, Realista, Urbano, Interior comercial, Arquitectura, Natural
y Cine, entre otros, piden oclusión y rebote en pantalla. Hora dorada y Terror piden oclusión
y niebla. Cine y Natural también piden niebla. En Ultra, Interior comercial,
Arquitectura, Noche neón y Noche lluviosa activan el reflejo del suelo. Los efectos se pueden
cambiar de forma independiente en Iluminación → Tecnologías. Los perfiles son
ajustes iniciales editables. No modifican el límite de FPS, el presupuesto de
la aplicación, la resolución del viewport ni el estilo de RafUI.

## Escenas existentes y agentes

La sección Tecnologías del panel de iluminación usa el catálogo de
`crates/raf_core/src/environment/presets.json`. Los 22 estilos del asistente
se suman a los seis ambientes previos. Los comandos de lectura devuelven las
claves disponibles, el parche y los valores resultantes sin cambiar el documento.

```text
/lighting.inspect preset=vivid
/lighting.inspect preset=commercial_interior
/lighting.set preset=commercial_interior
/lighting.set patch='{"technology":"optimized_improved","sky_reflections":true,"thin_glass":true,"ssao":true,"screen_gi":true,"volumetric_fog":false}'
/game.light action=create name=Lamp kind=point casts_shadows=true range=8
/game.light action=update target=Lamp casts_shadows=false
/lighting.set patch='{"ssao":false,"screen_gi":false,"volumetric_fog":false,"planar_reflections":false,"shadows.resolution":256,"near_cascade":false,"temporal":false,"auto_exposure":false,"sky.cloud_cover":0,"edge_filter":false,"bloom":0}'
```

Los estilos de Inicio rápido eligen un sol manual y suspenden el ciclo horario.
Para preservar un ciclo propio, inspecciona el parche y aplica únicamente los
campos deseados. Un agente adjunto debe usar la revisión actual y la vista
previa del gateway antes de mutar una escena.

## Controles de escena

- **Inspector → Superficie → Repetir geometría**. En una primitiva o malla
  estática opaca, define las filas, columnas y su separación en X y Z locales.
  Las copias comparten malla, material y una orden de instancias. El recorte por
  cámara considera el conjunto. Divide pasillos grandes por zonas. El nodo
  original conserva selección, lógica y colisión. Para productos que se recogen
  por separado, usa entidades individuales.
- Las variables numéricas de escena son `instance_columns`, `instance_rows`,
  `instance_step_x` e `instance_step_z`. Valores iniciales 1, 1, 2 y 2.
  Máximo 128 por eje y 1024 en total. Se admite separación negativa. Un
  arreglo inválido deja visible solo el original. Las copias consumen
  presupuesto de sombras y reciben luz horneada mediante probes. Al hornear,
  cada copia dentro de la región participa en la oclusión, los rebotes y los
  reflejos. Se conserva un único conjunto de coordenadas de lightmap por nodo.
  El presupuesto de triángulos cuenta todas las copias incluidas. Vuelve a
  hornear al modificar la separación o el número de instancias.
- **Inspector → Material**. Con un material local, prueba Vidrio, Metal, Mate
  o Emisión. Los deslizadores ajustan rugosidad, metalicidad, reflectancia
  dieléctrica en incidencia normal (0.04 por defecto) e intensidad de emisión
  (0 a 16). Un material vinculado muestra valores de su documento sin
  sobrescribirlo. Para ver el halo usa el ajuste cinematográfico y bloom
  mayor que cero. La emisión no crea automáticamente una luz de escena.
- **Iluminación → Tecnologías**. Usa iluminación mejorada y activa reflejos
  ambientales y vidrio fino para vidrio transparente. Ajusta la altura del
  reflejo a la Y mundial de la cara superior del piso. Afecta la franja del
  plano horizontal dentro de 2.5 cm. El shader busca hasta 12 puntos por
  fragmento de piso en la profundidad visible. Fuera del encuadre se mantiene
  el sombreado base. No se renderiza una segunda cámara.

```text
/lighting.set patch='{"technology":"optimized_improved","filmic":true,"bloom":0.22,"planar_reflections":true,"reflection_height":0,"sky_reflections":true,"thin_glass":true}'
```

## Rutas nativas

El proceso puede pedir una API exacta con `RAF_GRAPHICS_BACKEND`, por ejemplo
`vulkan` o `dx12` en una compilación Windows que incluya ambas. La selección
automática sigue disponible. La petición exacta no cambia de API en silencio.
Vulkan y DX12 comparten las fórmulas de profundidad y posprocesado HDR. Metal y
WebGPU comparten shaders de materiales y color, pero carecen de la misma ruta
de profundidad, historial y sombras locales. Las pruebas de Vulkan y DX12 no
certifican la presentación de Metal ni la web.

## Alcance y costos

- La escena HDR lineal recibe el ajuste de color antes de la interfaz. La
  salida de pantalla sigue siendo SDR. El filtro de bordes se integra en la
  resolución HDR de Vulkan y DX12. El bloom local añade ocho muestras en dos radios solo
  cuando se solicita. La ruta CPU aplica el ajuste de color por píxel y omite
  los efectos de vecindad de GPU.
- El material iluminado mejorado usa GGX, Smith y Fresnel para el sol y
  para luces puntuales y focos, incluidas las luces agrupadas. La geometría
  simple sin material conserva la ruta rápida por vértice. Las texturas de
  material aprovechan las derivadas para elegir mip cuando hay cadena de mip.
  El filtrado de normales modera destellos especulares con la varianza de la misma muestra.
  La vista de estudio del inspector muestra factores sobre esfera y cubo.
- Los reflejos ambientales combinan cielo, suelo y la banda baja de probes
  locales. El modo de vidrio fino usa refracción del entorno para materiales
  iluminados Blend con rugosidad menor a 0.3 y metalicidad menor a 0.1. La
  escena detrás del cristal se compone por alfa. No hay rayos de transmisión
  a través del espesor. Con horneado y espacio libre en el volumen de probes,
  la reflexión y refracción reciben una imagen local prefiltrada.
- El atlas dinámico de 2048 × 2048 admite dieciséis focos o hasta cuatro luces
  puntuales. Cada puntual usa cuatro proyecciones de 144° orientadas como un
  tetraedro y consume cuatro teselas. Las luces se empaquetan por influencia.
  Las demás luces siguen iluminando. El límite de alcance para participar es
  256 metros. La propiedad de luz es `casts_shadows`, apagada por defecto.
- La resolución HDR de Vulkan y DX12 usa la profundidad de la escena antes de
  superponer RafUI. `ssao` y `screen_gi` comparten la reconstrucción de normal
  y ocho muestras vecinas. El rebote solo conoce las superficies visibles.
  `volumetric_fog` integra seis segmentos por rayo hasta la primera superficie
  opaca, considera hasta dos luces locales y estima visibilidad solar con la profundidad visible. Puede perder
  oclusores fuera de cámara. Estos efectos permiten desactivar el historial.
  En ese caso se enlaza un buffer mínimo de 16 bytes sin escribir imágenes.
  `FrameMetrics.screen_lighting` identifica el modo y `screen_lighting_denied`
  indica que la ruta de producto no pudo admitirlo.
- La segunda cascada de Vulkan añade un mapa de profundidad de igual lado.
  Se reutiliza mientras no cambien proyección, región cercana y casters. El
  historial temporal usa dos bancos de color RGBM y profundidad con un tope
  de 64 MiB. El costo de los bancos es `16 * ancho * alto + 16` bytes, más
  416 bytes de parámetros. La medición usa 48 puntos del viewport sin lectura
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

## AGB Native Antialiasing

El compositor usa píxeles físicos del destino para RafUI y del rectángulo de
escena para las herramientas. Una esquina redondeada normal usa un quad de
seis vértices. El fragmento calcula la cobertura del relleno, el borde y el
recorte en una sola mezcla. Los trazos tienen extremos redondos. Dos segmentos
cortos contiguos con ancho, color y clip iguales pueden compartir una única
cobertura. Los casos de bordes multicolor, elipses con distintas proporciones
y recortes anidados que se cruzan conservan la ruta poligonal. Los cables de
Nodes usan una curva cúbica retenida, subdividida según curvatura y densidad.

En escena, `edge_filter` detecta contraste de luminancia y color. `temporal`
reproyecta hasta cuatro muestras vecinas, descarta las que no coinciden en
profundidad y limita el peso con la cobertura válida. Las herramientas finales
sin prueba de profundidad y el HUD se componen después del filtro. Los dibujos
intercalados con geometría, como las capas de una PCB, conservan su orden.
El ajuste de resolución del mundo no modifica el atlas tipográfico.

El MSAA opcional se solicita antes de crear el dispositivo con
`RAF_AGB_MSAA=2` o `RAF_AGB_MSAA=4`. Se limita a la escena HDR de Vulkan 1.2
con resolución de color y profundidad. Por defecto se usa una muestra. Se
elige el mayor valor compatible que no exceda la solicitud ni la memoria
libre ni la cuarta parte del presupuesto gráfico para los adjuntos extra.
Usar `ProductDevice::scene_samples()` tras configurar o redimensionar para
consultar el valor efectivo. Las dos imágenes temporales adicionales cuestan
aproximadamente `12 × ancho × alto × muestras` bytes, aparte de alineación del
driver. A 1920 × 1080 y 4× son unos 95 MiB. El modo de una muestra evita
ambas imágenes. En equipos modestos conviene empezar por el filtro espacial.

Las pruebas `native_aa_pixel_` de `raf_agb` son optativas y usan captura GPU
sin ventana. Comprueban cobertura parcial a varias densidades, límites del
viewport y estabilidad de las guías entre fases temporales. No sustituyen
una medición de tiempo de presentación en una ventana real.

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

Para comparar materiales, usa una carpeta vacía existente en `--out`. El
ejemplo guarda una captura PNG por variante sin reemplazar archivos previos.
Omite `--out` para medir sin exportar.

```text
cargo run -p raf_agb --features vulkan,desktop --example quality_cost -- --showcase --out=target_gnu/debug
```

La escena `--showcase` contiene 16 cubos en un lote, un piso, cuatro materiales
y una luz local. Cambiar la escena cambia el coste de la base. La siguiente
tabla corresponde a la escena sencilla **sin** `--showcase`.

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
