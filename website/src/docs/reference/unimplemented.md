# Not yet implemented

Every declared API that fails `NotImplemented` today, and every option or variant that does.

The Rust crate declares the whole planned API so its shape is settled early. The methods below are declared only in Rust, and each always fails with `ErrorCode::NotImplemented`. JavaScript and Python leave them out; they expose only working operations, though some accept the options listed under [Options and variants](#options-and-variants).

## Methods

Each table lists methods that always fail. A cursor or item type you can only get from one of them (such as `Image`) fails too.

### Text and conversion

| Method                  | Planned for                                                        |
| ----------------------- | ------------------------------------------------------------------ |
| `Page.tables`           | Tables                                                             |
| `Document.recognize`    | OCR                                                                |
| `Document.convert_from` | A document from HTML, Markdown, images, Office files or a template |

### Pages

| Method                                   | Planned for                          |
| ---------------------------------------- | ------------------------------------ |
| `Page.delete`                            | Deleting a page                      |
| `Page.index`, `Page.set_index`           | Reading and moving a page's position |
| `Page.label`                             | The page label                       |
| `Page.superimpose`                       | Drawing another page onto this one   |
| `Page.transition`, `Page.set_transition` | Presentation transitions             |
| `Document.impose`                        | Booklets, posters, tiles             |
| `Document.insert_toc`                    | A generated table of contents        |

To move or delete pages today, build a new document with `Document.insert_pages`: see [Combine and split](/docs/features/arrange).

### Drawing and editing

| Method                                                                         | Planned for                                          |
| ------------------------------------------------------------------------------ | ---------------------------------------------------- |
| `Page.draw_barcode`                                                            | Barcodes                                             |
| `Page.draw_chart`                                                              | Charts                                               |
| `Document.flatten`                                                             | Flattening annotations, fields, layers, transparency |
| `Page.images` and `Image.delete`, `info`, `layer`, `replace`, `write_to`       | Images on a page                                     |
| `Page.shapes` and `Shape.delete`, `info`, `layer`, `set_paint`, `transform_by` | Vector shapes                                        |
| `Document.fonts`, `Font.write_to`                                              | Fonts                                                |

### Annotations and forms

| Method                                         | Planned for                  |
| ---------------------------------------------- | ---------------------------- |
| `Annotation.write_to`                          | Writing an annotation's data |
| `Document.generate_appearances`                | Appearance streams           |
| `Document.export_data`, `Document.import_data` | FDF, XFDF, JSON, XML         |
| `Field.set_info`                               | Form fields                  |
| `Page.add_field`                               | Adding a form field          |
| `Document.xfa`, `Document.set_xfa`             | XFA forms                    |

### Navigation and metadata

| Method                                                                        | Planned for                                |
| ----------------------------------------------------------------------------- | ------------------------------------------ |
| `Bookmark.delete`, `Bookmark.set_info`                                        | Editing bookmarks                          |
| `Document.destinations`, `Document.set_destination`                           | Named destinations                         |
| `Document.viewer_settings`, `Document.set_viewer_settings`                    | Page layout, page mode, viewer preferences |
| `Document.label_ranges`, `set_label_range`, `delete_label_range`              | Page labels                                |
| `Document.scripts`, `Document.set_script`                                     | Document scripts                           |
| `Document.articles`, `Document.add_article`                                   | Article threads                            |
| `Document.layers`, `Document.add_layer`, `Layer.info`, `Layer.set_visibility` | Layers                                     |
| `Document.xmp`, `Document.set_xmp`                                            | XMP metadata                               |
| `Document.language`, `Document.set_language`                                  | The document language                      |

### Attachments

| Method                                                             | Planned for             |
| ------------------------------------------------------------------ | ----------------------- |
| `Document.attachments` and `Attachment.delete`, `info`, `write_to` | Embedded files          |
| `Document.add_attachment`                                          | Adding an embedded file |
| `Document.collection`, `Document.set_collection`                   | Portfolios              |

### Security and signatures

| Method                                                         | Planned for               |
| -------------------------------------------------------------- | ------------------------- |
| `Document.sanitize`                                            | Removing hidden data      |
| `Document.add_verification_data`, `Document.verification_data` | Long-term validation data |

### Compliance

| Method                                                 | Planned for                 |
| ------------------------------------------------------ | --------------------------- |
| `Document.validate`                                    | Checking against a standard |
| `Document.tag`                                         | Tagging for accessibility   |
| `Document.elements` and `Element.info`, `set_alt_text` | The structure tree          |
| `Document.output_intent`, `Document.set_output_intent` | Output intents              |

### Other

| Method                                                                   | Planned for                                                                                                    |
| ------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------- |
| `Page.export_vector`                                                     | SVG and PostScript                                                                                             |
| `Document.print`                                                         | Printing                                                                                                       |
| `Document.compare`                                                       | Comparing documents                                                                                            |
| `Document.revert`                                                        | Discarding unsaved changes                                                                                     |
| `Document.add_object`, `Document.set_object`, `Document.set_stream_data` | Writing objects                                                                                                |
| `Document.xref_entries`                                                  | The cross-reference table                                                                                      |
| `Source.from_reader`                                                     | Rust only: a source over a `Read + Seek` value; use `Source.from_read_at`. Python's `Source.from_reader` works |

## Options and variants

These operations work, but the listed values fail `NotImplemented`. Columns JS and Py say whether the binding accepts the value; where it does, it fails the same way.

| Operation                    | Fails `NotImplemented` for                                                                                                                              | JS     | Py     |
| ---------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------- | ------ | ------ |
| `Document.save`              | `mode` `InPlace`                                                                                                                                        | Yes    | Yes    |
|                              | `optimizations` with `Linearize`                                                                                                                        | Yes    | Yes    |
|                              | `color_space` `Rgb` or `Cmyk`                                                                                                                           | Yes    | Yes    |
|                              | `recipients`, `standards`, `version` set                                                                                                                | Yes    | Yes    |
|                              | `allow_loss` `true`                                                                                                                                     | Yes    | Yes    |
| `Page.render`                | `format` `Tiff` or `Heif`                                                                                                                               | Yes    | Yes    |
|                              | `color_space` `Cmyk`                                                                                                                                    | Yes    | Yes    |
|                              | `hidden_layers` not empty                                                                                                                               | Yes    | Yes    |
| `Page.add_annotation`        | `kind` `FreeText`, `RubberStamp`, `FileAttachment`, `Media` or `Model3d`                                                                                | Yes    | Yes    |
|                              | `kind` `Popup`, `Widget` or `Other`; a `javascript:` `target`                                                                                           | Yes    | Yes    |
| `Annotation.set_info`        | a `javascript:` `target`                                                                                                                                | Yes    | Yes    |
| `Document.convert_to`        | `format` `Docx`, `Xlsx`, `Json` or `Xml`                                                                                                                | Yes    | Yes    |
| `Page.draw_image`            | `mask` or `layer` set                                                                                                                                   | `mask` | `mask` |
| `Page.draw_path`             | `fill` or `stroke` a gradient; `pattern` set                                                                                                            | Yes    | Yes    |
|                              | `layer` set                                                                                                                                             | No     | No     |
| `Page.draw_text`             | `font` or a `fallback` neither [added nor standard](/docs/features/drawing#fonts), such as `Symbol`, `ZapfDingbats` or a font the document already held | Yes    | Yes    |
|                              | `color` a gradient                                                                                                                                      | Yes    | Yes    |
|                              | `direction` `RightToLeft` or `Vertical`, or `Auto` with a right-to-left character                                                                       | Yes    | Yes    |
|                              | `layer` set                                                                                                                                             | No     | No     |
| `Page.edit_text`             | a `font`, `fallback` or `color` `Page.draw_text` fails it for                                                                                           | Yes    | Yes    |
|                              | a right-to-left character in `text` or a paragraph edited; vertical writing on the page                                                                 | Yes    | Yes    |
| `Document.replace_text`      | a `fallback` `Page.draw_text` fails it for; a right-to-left character in `replacement` or a paragraph with a match                                      | Yes    | Yes    |
| `Document.stamp`             | `font` an added font; `font`, `color` or a character `Page.draw_text` fails it for                                                                      | Yes    | Yes    |
| `Document.split`             | `by` `Bookmarks` or `Size`                                                                                                                              | Yes    | Yes    |
| `Document.prepare_signature` | `kind` `DocumentTimestamp`                                                                                                                              | Yes    | Yes    |
| `PendingSignature.finalize`  | `private_key` without `signature`                                                                                                                       | Yes    | Yes    |
| `ResourcePolicy`             | `cache_limit`, `concurrency`, `temporary_directory`, `temporary_quota` set                                                                              | No     | No     |

No layer can be made or read yet, so the bindings type `hidden_layers` as empty and `layer` as `null` or `None`, and a [`TextSpan`](/docs/reference/types#textspan)'s `layer` is always none. JavaScript's `prepareSignature` fails `NotSeekable` first.

## Accepted but ignored

Rust only; the bindings do not expose these fields.

| Options       | Ignored fields                                        |
| ------------- | ----------------------------------------------------- |
| `OpenOptions` | `private_key`: certificate decryption is not used yet |

See each feature page's Limits section for partial behaviour that does not fail, and [Error codes](/docs/reference/error-codes) for `NotImplemented` (14).
