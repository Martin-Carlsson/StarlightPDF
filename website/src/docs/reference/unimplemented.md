# Not yet implemented

Every declared API that fails `NotImplemented` today, and every option or variant that does.

The Rust crate declares the whole planned API so its shape is settled early. The methods below are declared only in Rust, and each always fails with `ErrorCode::NotImplemented`. JavaScript and Python leave them out; they expose only working operations, though some accept the options listed under [Options and variants](#options-and-variants).

## Methods

Each table lists methods that always fail. A cursor or item type you can only get from one of them (such as `Hits`, `Field` or `Image`) fails too.

### Text and conversion

| Method                  | Planned for                                                        |
| ----------------------- | ------------------------------------------------------------------ |
| `Page.text`             | Text spans in reading order                                        |
| `Page.tables`           | Tables                                                             |
| `Document.search`       | Text search                                                        |
| `Document.recognize`    | OCR                                                                |
| `Document.replace_text` | Replacing text                                                     |
| `Document.convert_to`   | Export to text, Markdown, HTML, JSON, XML, DOCX, XLSX              |
| `Document.convert_from` | A document from HTML, Markdown, images, Office files or a template |

### Pages

| Method                                   | Planned for                                        |
| ---------------------------------------- | -------------------------------------------------- |
| `Page.delete`                            | Deleting a page                                    |
| `Page.index`, `Page.set_index`           | Reading and moving a page's position               |
| `Page.label`                             | The page label                                     |
| `Page.scale_by`                          | Scaling                                            |
| `Page.set_boundary`                      | Setting a page boundary                            |
| `Page.superimpose`                       | Drawing another page onto this one                 |
| `Page.transition`, `Page.set_transition` | Presentation transitions                           |
| `Page.user_space_matrix`                 | Converting between page and user-space coordinates |
| `Document.impose`                        | Booklets, posters, tiles                           |
| `Document.insert_toc`                    | A generated table of contents                      |

To move or delete pages today, build a new document with `Document.insert_pages`: see [Combine and split](/docs/features/arrange).

### Drawing and editing

| Method                                                                         | Planned for                                          |
| ------------------------------------------------------------------------------ | ---------------------------------------------------- |
| `Page.draw_barcode`                                                            | Barcodes                                             |
| `Page.draw_chart`                                                              | Charts                                               |
| `Document.add_font`                                                            | Embedding a font                                     |
| `Document.stamp`                                                               | Stamps and watermarks                                |
| `Document.flatten`                                                             | Flattening annotations, fields, layers, transparency |
| `Page.images` and `Image.delete`, `info`, `layer`, `replace`, `write_to`       | Images on a page                                     |
| `Page.shapes` and `Shape.delete`, `info`, `layer`, `set_paint`, `transform_by` | Vector shapes                                        |
| `Document.fonts` and `Font.info`, `write_to`                                   | Fonts                                                |

### Annotations and forms

| Method                                                                | Planned for                  |
| --------------------------------------------------------------------- | ---------------------------- |
| `Annotation.set_info`                                                 | Changing an annotation       |
| `Annotation.write_to`                                                 | Writing an annotation's data |
| `Document.generate_appearances`                                       | Appearance streams           |
| `Document.export_data`, `Document.import_data`                        | FDF, XFDF, JSON, XML         |
| `Document.fields` and `Field.delete`, `info`, `set_info`, `set_value` | Form fields                  |
| `Page.add_field`                                                      | Adding a form field          |
| `Document.xfa`, `Document.set_xfa`                                    | XFA forms                    |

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

| Method                                                                  | Planned for               |
| ----------------------------------------------------------------------- | ------------------------- |
| `Document.sanitize`                                                     | Removing hidden data      |
| `Document.prepare_signature` and `PendingSignature.to_sign`, `finalize` | Signing                   |
| `Document.signatures` and `Signature.info`, `verify`                    | Verifying signatures      |
| `Document.add_verification_data`, `Document.verification_data`          | Long-term validation data |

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

| Operation             | Fails `NotImplemented` for                                                                    | JS     | Py     |
| --------------------- | --------------------------------------------------------------------------------------------- | ------ | ------ |
| `Document.save`       | `mode` `Incremental` or `InPlace`                                                             | Yes    | Yes    |
|                       | `optimizations` with `Linearize`                                                              | Yes    | Yes    |
|                       | `color_space` `Rgb` or `Cmyk`                                                                 | Yes    | Yes    |
|                       | `cipher` other than `Unencrypted`                                                             | Yes    | Yes    |
|                       | `owner_password`, `user_password`, `recipients`, `restrictions`, `standards`, `version` set   | Yes    | Yes    |
|                       | `allow_loss` `true`                                                                           | Yes    | Yes    |
| `Page.render`         | `format` `Tiff` or `Heif`                                                                     | Yes    | Yes    |
|                       | `color_space` `Cmyk`                                                                          | Yes    | Yes    |
|                       | `hidden_layers` not empty                                                                     | Yes    | Yes    |
| `Page.blocks`         | `unit` other than `Character`, including the default `Paragraph`                              | Yes    | Yes    |
| `Page.add_annotation` | `kind` other than `Redact`, including the default `Note`                                      | Yes    | Yes    |
| `Page.draw_image`     | `mask` or `layer` set                                                                         | `mask` | `mask` |
| `Page.draw_path`      | `fill` or `stroke` a gradient; `pattern` set                                                  | Yes    | Yes    |
|                       | `layer` set                                                                                   | No     | No     |
| `Page.draw_text`      | `font` other than the [twelve standard fonts](/docs/features/drawing#fonts), such as `Symbol` | Yes    | Yes    |
|                       | `fallback` not empty; `color` a gradient                                                      | Yes    | Yes    |
|                       | `direction` `RightToLeft` or `Vertical`, or `Auto` with a right-to-left character             | Yes    | Yes    |
|                       | `layer` set                                                                                   | No     | No     |
| `Document.split`      | `by` `Bookmarks` or `Size`                                                                    | Yes    | Yes    |
| `ResourcePolicy`      | `cache_limit`, `concurrency`, `temporary_directory`, `temporary_quota` set                    | No     | No     |

No layer can be made yet, so the bindings type `hidden_layers` as empty and `layer` as `null` or `None`.

## Accepted but ignored

Rust only; the bindings do not expose these fields.

| Options                | Ignored fields                                                                            |
| ---------------------- | ----------------------------------------------------------------------------------------- |
| `OpenOptions`          | `private_key`: certificate decryption is not used yet                                     |
| `AddAnnotationOptions` | `author`, `contents`, `icon`, `line_ending`, `name`, `opacity`, `path`, `popup`, `target` |

See each feature page's Limits section for partial behaviour that does not fail, and [Error codes](/docs/reference/error-codes) for `NotImplemented` (14).
