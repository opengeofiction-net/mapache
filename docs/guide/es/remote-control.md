# Control remoto (enlaces «Editar en JOSM»)

[English](../remote-control.md) · Español

Mapache entiende el control remoto de JOSM. Por eso, los botones «Editar en
JOSM» de openstreetmap.org, Osmose, MapRoulette, el Tasking Manager y otras
herramientas abren Mapache en lugar de JOSM.

## Qué puedes hacer

- Haz clic en el botón de JOSM de un sitio web y Mapache irá a esa zona y
  descargará los datos de openstreetmap.org en una capa aparte (de
  OpenGeofiction si el enlace viene de uno de sus sitios, opengeofiction.net
  y sus subdominios).
- Algunos enlaces cambian datos o abren algo. Añaden etiquetas u objetos,
  importan, añaden imágenes desde una dirección o abren un archivo. Como
  cualquier página web puede enviarlos, esperan a que les des permiso. En
  cambio, los que solo acercan el mapa o descargan datos se ejecutan al
  momento.
- Si un enlace marca los datos como no aptos para subir, Mapache los abre
  en una capa de referencia de solo lectura.

## Tasking Manager

Cuando abres una tarea, su límite aparece como capa de referencia. Además,
se cargan las imágenes del proyecto y los datos de OSM alrededor de la
tarea, y el comentario del conjunto de cambios ya viene rellenado con los
hashtags del proyecto.

La lista de Capas y la revisión antes de subir muestran el nombre de la
tarea y del proyecto, con un enlace a la tarea. Desde ahí la bloqueas, la
marcas como mapeada o la validas. La revisión también te señala los
objetos que cambiaste fuera del límite de la tarea.

## Consejos

- Si JOSM está abierto, ocupa el puerto. En Ajustes → Interfaz → Control
  remoto puedes desactivar esta función o volver a intentarlo.
