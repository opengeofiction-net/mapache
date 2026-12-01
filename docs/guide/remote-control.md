# Remote control ("Edit in JOSM" links)

English · [Español](es/remote-control.md)

Mapache answers JOSM's remote control, so the "Edit in JOSM" buttons of
openstreetmap.org, Osmose, MapRoulette, the Tasking Manager and other
tools open in Mapache instead.

## What you can do

- Click a site's JOSM button: Mapache zooms there and downloads the data
  from openstreetmap.org into a layer of its own (from OpenGeofiction when
  the link comes from one of its sites, opengeofiction.net and its
  subdomains).
- Links that change data or open something (adding tags or objects,
  importing, imagery by address, opening a file) wait until you allow
  them, since any web page can send them. Zooming and downloading run at
  once.
- Links that mark data as not for upload open it as a read-only reference
  layer.

## Tasking Manager

The task's boundary opens as a reference layer, with the project's
imagery, the OSM data around the task and the changeset comment (with the
project's hashtags) filled in. The Layers list and the upload review name
the task and project and link to it (lock, mark as mapped or validate
there). The review also points out changed objects outside the task's
boundary.

## Tips

- If JOSM is open, it holds the port. Settings → Interface → Remote
  control turns this off or retries.
