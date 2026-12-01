# Edición

[English](../editing.md) · Español

Mapache no tiene modos. Lo que hagas con el ratón decide si seleccionas,
mueves, dibujas o desplazas el mapa. Al editar, las vías quedan conectadas de
verdad (comparten nodos) y no solo se tocan.

![La ventana principal, una calle seleccionada, las herramientas junto al mapa, sus campos y etiquetas a la derecha y las capas a la izquierda](images/editing.jpg)

## La ventana

- **Panel izquierdo** (Ctrl+B / ⌘B). Pestañas de Capas, Vista, Problemas, Cambios por
  subir e Historial. En **Capas**, las capas de datos, de referencia y de
  imágenes están en una misma lista. El ojo las muestra u oculta, con doble
  clic les cambias el nombre, la papelera las borra y el clic derecho ofrece
  más opciones.
- **Panel derecho** (Ctrl+Alt+B / ⌥⌘B). Las propiedades de lo que tengas
  seleccionado. Ctrl+\\ / ⌘\\ muestra u oculta los dos paneles.
- **Herramientas**. Las que sirven para la selección aparecen en una columna
  arriba a la izquierda del mapa. Al pasar el puntero sobre una (ahí o en el
  menú radial) ves una vista previa del resultado.
- **Paleta de comandos** (Ctrl+K / ⌘K). Busca acciones, preajustes, lugares,
  coordenadas (`19.43, -99.13`), consultas de etiquetas
  (`highway=residential name~mayor`) e identificadores (`w123`; si el objeto
  no está cargado, lo descarga).

## Seleccionar y moverse por el mapa

| Gesto | Qué hace |
| --- | --- |
| Clic / ⇧ + clic | Seleccionar / añadir a la selección |
| Arrastrar un objeto | Moverlo (o mover toda la selección) |
| Arrastrar sobre una zona vacía | Seleccionar con un rectángulo, o mover el mapa (mira abajo) |
| ⇧ + arrastrar / Alt + arrastrar (⌥ en macOS) sobre una zona vacía | Añadir a la selección con un rectángulo / seleccionar con un lazo |
| Arrastrar con el botón derecho o central, Espacio + arrastrar, flechas | Desplazar el mapa |
| Rueda, dos dedos, pellizco | Acercar o alejar donde está el cursor (con dos dedos también puedes mover el mapa, mira abajo) |
| F / Home / Z | Encuadrar la selección / todos los datos / un rectángulo que dibujas |
| Clic derecho | Menú radial con las herramientas para lo que hay bajo el puntero |

En Ajustes > Mapa > Ratón y trackpad eliges qué hace arrastrar sobre una
zona vacía. Puede seleccionar con un rectángulo, que es lo que hace de
entrada, o mover el mapa, como en iD. Si eliges mover el mapa, arrastrar
también lo mueve mientras dibujas una vía, y ⇧ + arrastrar sigue
seleccionando. Los dos dedos en el trackpad también pueden mover el mapa en
lugar de hacer zoom, y entonces haces zoom pellizcando o con Ctrl / ⌘ +
desplazar. Sin datos, o con la capa oculta,
arrastrar siempre mueve el mapa.

## Dibujar

- **Doble clic** en una zona vacía del mapa empieza una vía; doble clic en el
  extremo de una vía la continúa. Cada clic añade un nodo, que se engancha a
  nodos y vías cercanos. Para terminar, pulsa **Enter** o **Esc**, o haz clic
  en el último nodo; si haces clic en el primero, la vía se cierra.
- Mientras dibujas, **⇧** gira en pasos de 15°, y si **escribes una
  longitud** en metros, el siguiente nodo se coloca a esa distancia. Si tus
  dos últimos nodos están sobre una vía existente, **F** añade el siguiente
  nodo de esa vía (seguir la línea).
- **Arrastra un nodo** sobre otro para fusionarlos, o sobre una vía para
  unirlo a ella. Con **Alt / ⌥** lo colocas donde quieras, sin engancharse; con
  **⇧** se desliza a lo largo de su vía. En una vía seleccionada, arrastra
  el punto central de un tramo para añadir un nodo ahí.
- **Edificios**. Pulsa B y haz clic en una esquina, en la siguiente y luego
  donde acaba el ancho.

## Trabajar en una zona

- **Descargar área… (D; en macOS ⇧⌘D en el menú).** Arrastra un rectángulo y pulsa
  Enter para descargarlo. En la barra eliges el servidor (el de desarrollo,
  por defecto, OpenStreetMap u OpenGeofiction) y si quieres **Relaciones completas**. Lo
  descargado se añade a la capa activa sin pisar tus ediciones, y el mapa se
  ve rayado fuera de las zonas descargadas.
- **Descargar con una consulta** (menú Archivo, o Capas → Añadir). Descarga
  solo lo que coincide, por ejemplo `highway=bus_stop` o
  `building -addr:housenumber`, y lo deja seleccionado. También acepta
  Overpass QL: `{{bbox}}` es la zona (y también `{{center}}` y
  `{{geocodeArea:…}}` de overpass-turbo), y la consulta termina en
  `out meta;` para que los objetos se puedan editar. **Contar** dice cuánto
  traería una consulta; **Recientes** y **Guardadas** guardan tus consultas;
  **Actualizar datos** vuelve a ejecutar las consultas de la capa. Si
  Overpass va lento, elige otra instancia en Ajustes → Cuenta (**Probar las
  instancias** muestra cuál responde más rápido). Si la instancia que elegiste
  está saturada, Mapache manda la consulta a las demás instancias públicas;
  para que tus consultas vayan solo a la tuya, desmarca ahí **Si está
  saturada, probar las demás instancias públicas**.
- **Actualizar datos** / **Actualizar selección** (menú Archivo) traen la
  versión más reciente de lo que no has tocado. **Descargar vías y relaciones
  que lo usan** trae lo que usa la selección; conviene hacerlo antes de
  editar en el borde de la zona descargada.
- **Capas de referencia (Ctrl+⇧+O / ⇧⌘O).** GeoJSON, KML, KMZ o Shapefile. Haz
  clic en un polígono para **Descargar datos de OSM dentro**, o en una línea
  para **Descargar a lo largo**.
- Cada capa solo se puede subir al servidor del que vienen sus datos. Para
  juntar dos capas, haz clic derecho en una y elige **Fusionar con la capa
  activa**.

**Copiar y pegar.** Ctrl+C / ⌘C copia los objetos seleccionados con sus
etiquetas. Ctrl+V / ⌘V los pega como objetos nuevos donde está el puntero,
Ctrl+Alt+V / ⌥⌘V en su posición original (útil para pasar datos de una capa a
otra) y Ctrl+⇧+V / ⇧⌘V pega solo las etiquetas sobre la selección.

## Herramientas

- **Conectar.** Unir en los cruces (⇧J), Prolongar hasta la siguiente
  vía (X), Recortar sobrante (⇧T), Conectar extremos sueltos, Fusionar
  nodos, Desconectar (G).
- **Formas.** Vía paralela, Simplificar vía, Rotar, Escalar, Reflejar
  horizontal y verticalmente, Crear círculo, Extruir, Distribuir nodos,
  Hacer perpendicular, Duplicar (⇧D).
- **Áreas.** Unir áreas, Dividir área, Crear multipolígono (⇧M), Actualizar
  multipolígono.
- **Otras.** Dividir, combinar, Extraer punto (E) y Purgar (quita objetos de
  la capa sin borrarlos de OSM).

Las encuentras en la columna de herramientas, en el menú radial, en el menú
Herramientas y con Ctrl+K / ⌘K. Las que tienen opciones se aplican al momento con los
últimos valores usados; después puedes cambiarlos en el pequeño panel que
aparece bajo la barra de escala, y la herramienta se rehace al instante.

## Relaciones e historial

- **Relaciones** aparece bajo cada capa de datos, en la pestaña Capas, con las
  relaciones en forma de árbol. Un clic la selecciona, doble clic la encuadra
  y el botón de foco muestra solo esa. Al seleccionar una relación ves sus
  miembros (puedes editar los roles, reordenarlos o usar **Ordenar
  miembros**), con los huecos marcados en rojo. Cualquier objeto tiene
  **Añadir a relación…**.
- **Historial** (panel izquierdo, pestaña del reloj). Las ediciones de esta
  sesión. Haz clic en una para volver atrás o adelante hasta ese punto.
  **Historial** (H) muestra todas las versiones del objeto seleccionado en
  openstreetmap.org.
- En la cabecera de las propiedades verás la longitud, el área y el
  perímetro, o las coordenadas.

El validador se explica en [Comprobar y subir](checking-and-uploading.md).
