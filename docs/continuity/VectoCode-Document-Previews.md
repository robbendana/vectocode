# Document and slide previews

Open **Review → Add a review copy**. For a saved item, choose **Open review board**. Enter a physical page or slide number to jump directly to it, including page 31 and later. Use **Compare** to view a previous revision alongside the current one. If the older revision lacks that page, choose a number present in both. Your source file stays unchanged. The engine stores a separate local review copy and its revisions.

| Input | Local requirements | Result |
| --- | --- | --- |
| PDF | Python 3, Bubblewrap and Poppler tools `pdfinfo`, `pdftoppm` and `pdftotext` | Page image and available text |
| Word DOCX and OpenDocument ODT | PDF requirements plus LibreOffice Writer | Static page preview |
| PowerPoint PPTX and OpenDocument ODP | PDF requirements plus LibreOffice Impress | Static slide preview |
| Markdown and plain text | No conversion utilities | Direct text review, up to 1 MiB |

Linux requires an installed `/usr/bin/bwrap` with working unprivileged isolation and the tools above. On Windows, the adapter looks for the installed WSL package and runs the same Linux toolchain in the default WSL 2 distribution. This path requires an existing, configured distribution. It was not tested on Windows. Other systems, including native macOS, can import static page images instead. The engine never installs or starts a setup wizard for missing tools.

Only a validated extension and the supplied bytes enter a disposable Linux sandbox. It has no project or home directory mounts and no network access. Office macros are disabled. The converter rejects unsafe packages, including active content, external resources and embedded objects. Encrypted or malformed files, old binary Office formats, macro-enabled documents and oversized packages can fail. Export an unencrypted static PDF or page images from a trusted application to continue.

Page numbering starts at one and refers to the physical order. The app requests one preview at a time. The converter accepts windows of 1–12 pages and reports the actual document length. This is a limit on work per request, independent of the total page count. An Office document may require a full layout pass before rendering a requested page. Complex files can take longer or exceed the time limit. Fonts and pagination can differ from the authoring application. Animations, embedded media and OCR are unavailable in static previews.

- Binary uploads are limited to 24 MiB. An expanded Office package is limited to 96 MiB, 2,500 entries and 16 MiB per XML part.
- Each conversion uses up to 192 MiB of temporary storage with an 80-second execution deadline. A preview window allows up to 30 MiB of PNG data. Images have a maximum side of 1,600 pixels. Text extraction is capped at 32,768 UTF-8 bytes per page.
- Side-by-side comparisons serialize conversion work. If another request is queued, wait for the existing preview to finish and retry.

Linux tests rendered synthetic PDF, DOCX, PPTX, ODT and ODP files with real tools. They checked page counts, nonempty images and text. A 31-page PDF, a 77-page PDF, a 40-page DOCX and a 40-slide PPTX covered direct jumps to page 31, a range starting at 29 and the final two pages. Invalid page requests and Office fixtures with active or linked content were rejected. A scanned page can display correctly without extractable text.
