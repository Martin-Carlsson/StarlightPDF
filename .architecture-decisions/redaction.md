# Redaction

## Meshes under a mark

A mark can meet part of a mesh shading (types 4 to 7), whose data holds each vertex's place and colour. Redaction copies the mesh without each triangle or patch whose control points' hull meets a mark (ISO 32000-2:2020, 8.7.4.5.5 to 8.7.4.5.8), and fails `Unsupported` where the mesh cannot be read or is still drawn where no copy stands for it. An element goes whole: a patch cut along a mark's edge cannot keep its colours, and clipping alone leaves its data in the file. The price is the part of a removed element outside the mark, left unpainted, and refusing a mesh drawn both under a mark and elsewhere.
