# Editor RafUI

Estado: activo. Este documento es la autoridad funcional del frontend del
editor construido con RafUI. No es una especificacion de backend ni sustituye
`docs/RENDERER.md`, que conserva el contrato del renderer.

## Autoridad y precedencia

Para cualquier cambio de interfaz, consultar en este orden:

1. `Agent.md` para las reglas del repositorio.
2. `.ai/SYSTEM_TRUTH.md` para los limites arquitectonicos actuales.
3. `docs/RAF_UI.md` para el contrato tecnico de RafUI.
4. Este documento para el shell, workbenches y paneles del editor.
5. `.ai/STUDIO_GRADE_UI.md` para defaults visuales, jerarquia, materiales y
   criterios de calidad.
6. `docs/APIGRAPHICBASIC.md` y `docs/RENDERER.md` para la ruta grafica.

Los documentos dentro de `docs/archive/`, `.ai/archive/` y
`.ulpi/design/archive/` son contexto historico o propuestas. No son
autoridad de implementacion. Un brief vigente dentro de `.ulpi/design/` puede
refinar una pantalla concreta, pero no redefine la arquitectura ni la
identidad global por accidente.

## Alcance del editor

El editor tiene dos contextos de producto:

- Game: escena, viewport 2D/3D, Hierarchy, Inspector, Assets, Project,
  Console, Nodes y Agent.
- Electronics: schematic, PCB, navigator, inspector, DRC y Simulation.

Game y Electronics comparten shell, RafUI, toolbar general, dock y Settings,
pero no deben mezclar paneles especificos de su dominio. DRC y Simulation
pertenecen a Electronics. Si un panel aun no tiene implementacion completa,
debe mostrar `Work in progress` de forma intencional y no inventar datos.

## Limites de ownership

### Surface

Las superficies declarativas construyen el documento RafUI: texto, layout,
controles, estados visuales y acciones semanticas. No deben ejecutar mutaciones
de escena, escribir persistencia por frame ni dibujar directamente con una
API grafica.

### Host

Los hosts conservan estado temporal y coordinan foco, docking, resize,
animaciones, scroll, menus contextuales, drag and drop, invalidacion y
persistencia de layout. Un host puede solicitar una nueva revision de surface,
pero no debe reconstruir todo el editor por cada movimiento del puntero.

### Dominio y comandos

La escena, documentos de proyecto, historial, undo/redo, runtime y acciones de
editor son propiedad de sus modulos de dominio o del Command Gateway. La UI
emite comandos tipados y refleja el estado confirmado. No crea un segundo
modelo paralelo del mundo.

### Graficos

RafUI entrega sus documentos al pipeline de ApiGraphicBasic. WGPU puede ser el
backend privado actual cuando AGB lo requiera. El toolkit retirado no es una
ruta de implementacion nueva y ningun puente heredado debe recibir funciones.

## Shell y layout

La composicion base del workbench es:

- barra global superior;
- panel lateral izquierdo para navegacion y Hierarchy;
- viewport central;
- Inspector a la derecha;
- downbar inferior con paneles del contexto activo;
- status bar inferior.

Los paneles son docks reales: pueden abrirse, cerrarse, redimensionarse,
reordenarse y restaurar su layout persistido. El layout debe responder al
tamano de ventana y a la escala DPI sin cortar textos ni convertir cada tab en
un icono sin etiqueta cuando hay espacio suficiente.

Reglas de responsive:

- ancho normal: etiqueta y controles principales visibles;
- ancho compacto: reducir padding y ocultar solo acciones secundarias;
- ancho minimo: mantener icono, etiqueta esencial y tooltip;
- nunca ocultar nombres importantes si existe espacio razonable para ellos;
- usar overflow o scroll horizontal antes de truncar una etiqueta critica;
- calcular tamano por contenido intrinseco y areas seguras de texto.

## Game workbench

### Hierarchy, World, Project Settings y dock

El workbench Game no tiene barra de workspaces ni ventanas propias por
herramienta. El panel Hierarchy concentra la navegacion con cuatro tabs:
`Scene`, `World`, `Interfaces` y `Project Settings`.

- `World` agrupa los sistemas del mundo (Environment, Lighting, Terrain,
  Navigation, Audio, Post FX, Physics y Streaming) en el navegador izquierdo;
  el panel derecho del Inspector muestra el sistema activo. Al seleccionar
  Environment o Lighting aparecen tambien las secciones de iluminacion. El
  encabezado de World ofrece el acceso directo al menu inline contextual.
- `Project Settings` vive en Hierarchy, inspirado en la antigua pestana de
  Lighting: las categorias (General, Editor, Graphics, World, Runtime,
  Scripting) se eligen a la izquierda y sus controles se editan en el panel
  derecho, sin modal.
- `Interfaces` muestra el arbol del documento y el Inspector de interfaz en la
  misma region de Hierarchy/Inspector, manteniendo las cuatro tabs visibles
  para volver a Scene, World o Project Settings.

El dock inferior de Game tiene `Console` como unica salida (sin tabs Problems
ni Jobs separadas), `Nodes` y `Animation` a la izquierda, y `Assets` a la
derecha. Animation conserva todas sus propiedades en el downbar. Add Component
sigue siendo un modal del Inspector con acciones reales (Particle System sobre
assets .rafparticle, Camera y Audio Source sobre clips importados); su seccion
de particulas reutiliza el mismo picker y los mismos comandos que el menu
inline. Electronics conserva sus tabs y defaults propios.

### Menu inline contextual y particulas

- Click derecho rapido en el viewport (sin arrastre; el arrastre derecho sigue
  orbitando la camara) abre el menu inline anclado al puntero. Tambien se abre
  desde el boton `+` del rail izquierdo de gizmos y desde World. Es un popover
  retenido RafUI translucido gris con tinte violeta, clamped/flipped a la
  ventana, con scroll interno y animacion corta. No usa scrim ni bloquea el
  viewport. Click izquierdo dentro del panel no lo cierra; solo click fuera,
  `Escape` o su accion de cierre lo descarta.
- El registro declarativo de entradas (`native_workbench_inline_palette/registry.rs`)
  alimenta la fila superior de iconos cuadrados con tooltip (Agregar, Duplicar,
  Copiar, Pegar, Enfocar, Renombrar, Eliminar, Snap/Cuadricula) y las opciones
  grandes con etiqueta: Entidad vacia, Primitivas (Cube, Sphere, Plane,
  Cylinder, Capsule), Camara, Luz (Point/Spot), Audio Source, Particle System
  (plantillas Blank/Fire/Smoke/Sparks/Rain/Dust/Magic, assets `.rafparticle`
  con busqueda) y Beta (Imagen en cara con `material.create` + `game.mesh`,
  Marcador de spawn con `game.spawn`, Volumen de trigger con `game.trigger`).
- Las subpaginas se expanden inline con breadcrumb y atras. Sin seleccion se
  crea una entidad nueva; las acciones que requieren seleccion se deshabilitan
  con motivo visible y las de componente ofrecen Nueva entidad / Adjuntar a
  seleccionada. Todo cambio de escena usa comandos reales con undo, revision y
  salida en consola; las superficies solo emiten comandos semanticos.
- `World > Particles` ya no existe como pagina ni editor plano. Un asset
  `.rafparticle` se edita en el panel derecho contextual (secciones
  colapsables/contextuales: Asset, Budget, Emision, Forma, curvas, gradiente,
  Flipbook y Colision) con guardado confirmado. Doble clic en Assets abre ese
  editor; si no hay entidad de preview en la escena ofrece `Colocar en escena`.
  La entidad con `Particle System` conserva su tarjeta en el Inspector con
  controles de reproduccion, calidad, tinte y el acceso `Editar asset`.
- El preview vivo usa un snapshot inmutable del borrador enviado al
  `ParticleRenderer` existente y sustituido por ruta de asset normalizada; no
  escribe el archivo ni muta la escena. El formato `.rafparticle`, host,
  comandos, runtime, CLI/MCP y scripting no cambian.

### Hierarchy

Hierarchy muestra la estructura real que expone el modelo de escena. Debe
conservar World, padres, hijos, chevrons, indentacion, seleccion, visibilidad,
bloqueo y menu contextual cuando esos datos existan en el modelo actual.

La fila debe separar semanticamente:

- expandir o contraer;
- icono de tipo;
- nombre y seleccion;
- visibilidad;
- bloqueo;
- acciones adicionales.

La busqueda y los filtros deben conservar la relacion padre-hijo necesaria para
entender por que un resultado aparece. La seleccion de Hierarchy debe
sincronizarse con viewport e Inspector usando el estado de escena existente.

### Viewport

El viewport Game conserva sus dos toolbars flotantes historicas con los
colores de la paleta activa:

- toolbar horizontal superior de contexto: conmutador 2D/3D, acciones de
  visualizacion, grid, labels y menu de acciones;
- rail vertical de herramientas: seleccionar, mover, rotar, escalar,
  encuadrar, reset, crear primitiva y estilo de construccion.

No hay boton flotante de Interfaces sobre la escena. El compass del viewport se
oculta mientras hay un modal abierto.

Cada control debe tener etiqueta o tooltip, estado normal, hover, activo,
deshabilitado y foco. El naranja comunica seleccion, foco o accion primaria;
no se usa para pintar todos los botones a la vez. Los overlays flotantes no
deben modificar el layout del panel central ni bloquear innecesariamente la
interaccion con la escena.

Los labels del viewport deben seguir la politica existente del renderer:
mostrar prioridad a seleccion y hover, evitar acumulacion y ofrecer un modo
explicito para mostrar todos cuando exista soporte.

### Inspector

Inspector es un panel de propiedades del objeto seleccionado, no un panel de
creacion de primitivas. La UI solo debe mostrar campos que el backend actual
pueda leer o modificar.

La organizacion visual preferida es por secciones colapsables:

- Identity;
- Transform;
- Appearance;
- Components;
- Metadata;
- Debug.

When interface authoring is active in the Interfaces Hierarchy tab, Properties
projects the selected UI element from the interface document through the same
inspector shell. Sessions remains available. The interface document tree
occupies the Hierarchy region and keeps the Scene/World/Interfaces/Project
Settings tabs visible, while the main editing view is over the scene. The
isolated canvas is an optional authoring view. These UI nodes are not scene
entities. New game-interface elements use neutral/white defaults independently
of the editor chrome palette. See [Game interfaces](GAME_UI.md) for the creator
workflow and [RafUI authoring](RAF_UI_AUTHORING.md) for Rust integration.

Transform debe priorizar campos numericos editables para precision y puede
ofrecer sliders como control complementario. Position, Rotation y Scale deben
mantener alineacion X/Y/Z, unidades consistentes y reset contextual.

Valores como color deben usar un control de color real o un selector de color
entendible, no tres sliders RGB como unica interfaz. Dropdowns son preferibles
cuando el valor pertenece a un conjunto cerrado, por ejemplo tipo de forma,
modo, layer o fisica, siempre que esa opcion exista realmente en el modelo.

Los botones de creacion de Empty, Cube, Sphere, Plane o Cylinder no deben
parecer propiedades del objeto seleccionado. Deben vivir en la accion de
creacion, el menu contextual o el boton `+`, segun lo que ya soporte el
backend.

El estado vacio del Inspector debe explicar que hacer sin simular propiedades.
Los toggles Visible y Lock deben comunicar claramente su estado actual.

### Assets, Console, Nodes, Animation y Agent

Console, Nodes y Animation forman la columna izquierda del dock inferior de
Game y Assets la derecha. Console es la unica salida del editor: los avisos y
errores reales se leen ahi con sus filtros de severidad, sin tabs Problems ni
Jobs separadas. Animation conserva en el downbar todas sus propiedades,
controles de reproduccion y pistas; Nodes mantiene su editor en su columna del
dock. Deben compartir cabeceras, espaciado, iconografia y estados vacios, sin
inventar datos cuando no hay actividad.

Agent se abre desde el menu superior Agents (workspace dedicado), no como tab
del downbar. Su historial, streaming, herramientas y aprobaciones siguen siendo
responsabilidad de `raf_ai` y sus hosts; el shell solo presenta estado y
acciones.

## Electronics workbench

Electronics usa el mismo shell visual, pero su navegacion y downbar deben
priorizar schematic, PCB, navigator, inspector, DRC y Simulation. DRC y
Simulation no deben aparecer como paneles activos del workbench Game.

Las tareas pesadas de DRC y Simulation deben conservar su ejecucion fuera del
hilo de UI, con estado explicito de progreso, resultado, error y cancelacion.
La UI no debe bloquear el viewport mientras espera resultados.

### Distribución y controles CAD

- La barra superior agrupa selección, colocación, ruteo, contorno y navegación.
  En ventanas estrechas se usa la barra compacta. La pestaña del documento y los
  controles de capa, ancho, cuadrícula y zoom quedan fuera del lienzo.
- A la izquierda, Proyecto y Biblioteca separan documentos, inventario,
  Componentes y Huellas. El catálogo físico se explora con o sin selección;
  el inspector conserva la geometría, dimensiones, mapeo y destino de la
  asignación mientras el lienzo permanece interactivo.
- A la derecha, Propiedades, Apariencia y Redes tienen alcances explícitos.
  X, Y y rotación aplican con Enter y se descartan con Esc. El inspector de
  pista muestra red, ancho, longitud, capa y vértices. Referencia y valor
  controlan la vista de toda la placa. Las etiquetas priorizan la selección
  y evitan huellas, otras etiquetas y el minimapa. El inspector conserva
  los datos completos cuando falta espacio en pantalla.
- La barra inferior termina antes del inspector. Conserva las pestañas
  guardadas, agrupa los filtros de consola en su cabecera y abre DRC o
  Simulación con el resultado nuevo desde la primera fila.
- El minimapa es plegable. El encuadre reserva su espacio cuando el lienzo
  es lo bastante ancho. La imagen del minimapa reutiliza su caché durante
  pan y zoom; el marco de cámara se actualiza por separado.

`EditorFrameLayout::electronics_canvas_for_pcb` da el mismo rectángulo a
render, cámara, etiquetas, encuadre e input. Las reglas y la cuadrícula ajustan
su densidad al zoom. Electronics usa una base de texto de 14 px y respeta
preferencias mayores. Games comparte el estilo de la barra inferior y la
consola. El acceso a 3D sigue en beta.

Ver [flujo físico de PCB](ARCHITECTURE.md#pcb-fabrication-workflow),
[laboratorio](AGENT_WORKSPACE.md#electronics-laboratory) y
[evidencia de QA](STABILIZATION_STATUS.md#electronics-beta-preview).

## Settings

Settings es compartido cuando una opcion afecta al editor completo: tema,
escala, reduced motion, contraste, idioma, providers y preferencias de
renderizado que ya existan. Se presenta como un modal flotante movible sobre
el Hub o el workbench, con busqueda, navegacion agrupada y un unico espacio de
propiedades desplazable.

Las opciones exclusivas de Hierarchy, Inspector, Game o Electronics deben
permanecer en su contexto o en una subseccion claramente etiquetada. No se
duplican opciones antiguas: se adapta la opcion existente si su comportamiento
tambien aplica al panel nuevo y se documenta la migracion.

Toda opcion debe tener estado draft, aplicar/cancelar y persistencia coherente
con el host actual. Las preferencias de Game y Electronics se separan en la
UI cuando su dominio difiere; el grid y snap compartidos siguen siendo
preferencias del editor. Nodes participa en este contrato como superficie de
autoría retained: su documento se describe en `docs/NODES_SYSTEM.md` y sus
mutaciones pasan por el runtime/comando nativo. No se agrega una opcion solo para ocultar un bug de
layout que debe corregirse en la superficie o el host.

## Interaccion y foco

- Un campo de texto captura teclado mientras esta activo.
- Ctrl+A, doble clic para palabra y seleccion por arrastre pertenecen al
  control de texto RafUI.
- Mientras un campo captura teclado, WASD y atajos del viewport no deben mover
  la camara ni ejecutar acciones de otra superficie.
- Menus contextuales, drag and drop y overlays deben tener captura y
  liberacion de puntero deterministas.
- Los modales de Assets se componen en una capa superior a compass, busqueda y
  tarjetas. Su fondo es opaco, el backdrop va debajo del dialogo y las capas
  del host se suprimen mientras el modal esta abierto.
- Escape cancela renombrado, menu o drag cuando el control es propietario del
  gesto.
- Las animaciones de apertura, cierre, reveal y drag viven en el host y no
  deben invalidar todo el editor cuando solo cambia un overlay.

## Contrato 2D de juego

- La vista 2D del viewport es solo una camara de autoria. No crea otro editor,
  otro mundo ni un entorno separado de assets.
- El modo 2D del juego es un contrato persistido en
  `ProjectSettings.runtime.view_mode`. El mundo sigue siendo 3D.
- La camara del juego se vincula por UUID a una entidad normal de la escena con
  el componente `GameCamera`. En modo 2D debe ser ortografica.
- El Hub configura y vincula automaticamente la camara cuando el proyecto Game
  se crea con vista inicial 2D.
- Project Settings ofrece una lista legible de camaras de la escena; no se
  escriben UUIDs a mano.
- Al dar Play en modo 2D, un contrato invalido se reporta en la consola y no
  arranca el runtime. No se abre un modal ni se inventa una camara de engine.

## Rendimiento e invalidacion

El editor debe permanecer utilizable en hardware de bajo consumo.

- No clonar el SceneGraph ni el documento completo en cada frame.
- Cachear superficies y datos derivados por revision.
- Virtualizar listas grandes y construir solo filas visibles mas overscan.
- Invalidar por cambios reales: datos, foco, hover, scroll, animacion o
  ventana; no por ruido de movimiento global que no afecte a la superficie.
- No escribir persistencia por frame.
- Mantener overlays y menus fuera del arbol pesado cuando sea posible.
- Medir tiempo de compilacion, cache hit, draw calls, atlas, target y repaint
  antes de atribuir una caida de FPS a un panel.

## Iconos y lenguaje visual

Los iconos de editor son recursos semanticos compartidos, preferentemente
vectoriales o rasterizados desde una fuente de alta resolucion y empaquetados
en atlas. No se generan manualmente por fila ni se cargan PNG independientes
para cada entidad.

Iconos normales usan blanco o gris lineal. Naranja queda reservado para
seleccion, foco, accion primaria y estado activo. Todos los paneles deben
compartir peso, tamano optico, padding y contraste.

## Estados y documentos auxiliares

Usar estos estados al crear documentacion o funciones:

- `current`: contrato activo;
- `transitional`: puente o migracion vigente;
- `work_in_progress`: visible pero incompleto;
- `planned`: aprobado, aun no implementado;
- `historical`: contexto que no debe guiar implementacion;
- `deprecated`: retirado o reemplazado.

Los documentos auxiliares de una funcion concreta deben enlazar aqui y no
redefinir la arquitectura. Las propuestas visuales pueden permanecer en
`.ulpi/design/archive/` para referencia, pero no deben estar en la cadena de
lectura automatica de una IA.

## Puerta de validacion

Antes de declarar una superficie terminada:

1. Confirmar ownership y que no se introdujo una segunda UI toolkit.
2. Revisar overflow, texto, foco, teclado, scroll, estados y escala DPI.
3. Verificar Game y Electronics en layouts separados.
4. Ejecutar `cargo fmt --check` y los checks focalizados disponibles despues
   de terminar el pase de codigo.
5. Abrir el ejecutable y revisar visualmente las interacciones principales.
6. Registrar cualquier fallo preexistente o cambio concurrente por separado.

> Developed by Yoll. More info: [yoll.site](https://yoll.site).
