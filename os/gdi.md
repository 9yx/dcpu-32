English · [Русский](gdi.ru.md) · [简体中文](gdi.zh-Hans.md) · [日本語](gdi.ja.md)

<a id="gdi-в-гостевой-ос-dcpu-32"></a>

# GDI in the DCPU-32 guest OS

The `dcpu32-gdi` library provides a native 32-bit rasterization API. The reference behavior is Windows GDI 1.x, in particular the studied CompuData OEM release. Coordinates and extents are signed `i32`, color is `COLORREF` in a `u32` word (`0x00BBGGRR`), typed handles of objects and contexts occupy 32 bits. Bitmaps use memory provided by the application.

<a id="профиль-hercules"></a>

## Hercules profile

Build the [guest toolchain](README.md) and install the SDL3 development library. From the project root, run

```sh
make -C os graphics
```

The image loads [gdi-demo](programs/src/bin/gdi-demo.rs). The example draws a rectangle, a line segment, and the frame of an elliptical region and shows the result in a Hercules window. The profile uses 40 MiB of RAM so that at `fork` there is enough memory for a copy of the process with a 32-bit surface. The headless check loads the same guest programs and compares the visible pixels

```sh
make -C os graphics-check
```

The application selects the `DISPLAY` driver and requests the Hercules characteristics via `CreateIC`, allocates a compatible bitmap, and opens an on-screen `CreateDC`. `InternalCreateDC` distinguishes a characteristics request, on-screen output, and a compatible DC in memory. The driver receives explicit initialization data or the saved port data. The characteristics request checks the device via POSIX and 9P. The on-screen context enables video via `/dev/hgcctl`, and the compatible DC uses local rasterization. For the line segment, the application creates a named metafile in `/tmp`, loads it via POSIX, and plays it back into the on-screen bitmap. [Device contexts](gdi/src/device.rs) · [Hercules adapter](programs/src/hgc.rs) · [File adapter](programs/src/gdi_files.rs)

The Hercules on-screen DC converts color via CDMAGDA before the raster operation. White is selected on `R + G + B ≥ 382`. The adapter packs the screen at one bit per pixel and writes it to the shared Sysmem pages via `mmap(MAP_SHARED)` and publishes it with a show command. The format contains exactly 31 320 bytes per frame, 348 consecutive rows of 90 bytes, from the top row to the bottom. Bit 7 corresponds to the leftmost pixel of the byte. [Frame packing](programs/src/hgc.rs)

- In the graphics profile, the POSIX server mounts the graphics driver tree under `/dev`. The control file `/dev/sysmem-hgc` is available to the owner with UID 0. Only one collection is active for on-screen display at a time.
- `/dev/hgcctl` is writable by the owner with UID 0 and accepts a one-byte command. `0` and `1` turn video off and on while preserving the mode and page. `2` returns Hercules to text mode 80×25, `3` restores mode 720×348 and the initial raster `0x55`. While a display collection is open, changing the mode returns `EBUSY`. In text mode, opening `/dev/sysmem-hgc` returns the same result.
- `/dev/gdifontctl` accepts adding and removing session fonts, `/dev/gdifonts` provides a consistent snapshot. Loading requires a complete NE module and valid raster or vector resources. If a write is incomplete, closing discards the loaded part. Multiple processes can hold the snapshot simultaneously. Opening a change stream while readers or a writer are active returns `EBUSY`. [Session directory](user/src/ninep/font_session.rs)
- `/dev/lpt1` accepts a byte stream from the Hercules printer. While the stream is open, a second writer receives `EBUSY`. The service writes the data to `3BC`, switches `STROBE` to `3BE`, and waits for the release of `BUSY` and `ACK` via `3BD`. The emulator parameter `--hgc-printer NEW_FILE` preserves the bytes received by the board. [MMIO adapter](user/src/bin/hgc-server.rs) · [Hercules GB101 manual](https://www.dosdays.co.uk/media/hercules/hgc/GB101_Owners-Manual_text.pdf)
- The graphics service receives the frame index via 9P. Closing the collection without a show command leaves the visible page unchanged. [Sysmem contract](sysmem.md)
- The isolated server writes to a hidden VRAM page in the four HGC banks. After receiving a complete frame, it switches the page. The loader maps the registers and VRAM as user RW/NX only for the graphics server. The microkernel allows IPC with this endpoint to the POSIX broker.
- `/tmp` is served by the active tmpfs, the archive remains a separate 9P export for reading. [9P protocol](9p.md) · [Graphics export tree](user/src/ninep/graphics.rs) · [MMIO adapter](user/src/bin/hgc-server.rs) · [Board](../docs/hgc.md)

<a id="fontations-и-opentype"></a>

## Fontations and OpenType

The guest adapter `dcpu32_programs::opentype::OpenTypeFace` is built with the `fontations` feature. `open(path, index)` opens the font through POSIX and 9P and selects a face in the file. Skrifa maps Unicode characters and supplies outlines. The GPI OpenType renderer rasterizes them with Vello CPU. The adapter can write to GDI or decode bytes using the active `LC_CTYPE` and draw into a GPI presentation space. The guest check uses GPI and publishes the resulting Hercules frame through Sysmem. [GPI OpenType](gpi/src/opentype.rs) · [POSIX](programs/src/opentype.rs)

Fontations fits the outlines to the monochrome pixel grid before Vello CPU rasterizes them. Layout continues to use the face’s advance widths.

The desktop can mount an OpenType system face with `make -C os pm-desktop PM_SYSTEM_FONT=/absolute/path/to/font.ttf`. The archive exposes it as `/usr/share/fonts/pm-system.ttf`. Native PM applications initialize `LC_CTYPE` from the process environment. On a standard presentation space, window titles and WinDrawText use the installed face, and WinDrawText uses its advance widths for measurement and wrapping. Menu layout, hit testing, and painting use the same installed face metrics for labels and shortcuts. Entry fields use the same glyph advances for drawing, caret placement, selection, and mouse hit testing. PM messages still report byte offsets. Password fields measure and display one mask glyph per decoded character. The built-in Hercules face is available when the archive has no system face.

When an image includes an OpenType system font, the build prepares 1-bit glyph masks at 12 pixels in `pm-system.masks`. Each PM process loads matching masks through POSIX/9P into its bounded cache. Larger glyphs and cache misses use the regular rasterizer.

This interface draws outline glyphs at the default variation values. It uses monochrome coverage and a separate advance for each glyph. Shaping, kerning, variation selection, color glyphs, and OpenType registration in the GDI system directory require a separate implementation.

```sh
make -C os fontations-check FONT_FILE=/absolute/path/to/NotoSans-Regular.ttf
```

The check places the specified file into the guest 9P archive as `/font.ttf`, and `font-demo` opens it and draws a string. The host test checks the visible Hercules pixels. [Guest program](programs/src/bin/font-demo.rs) · [End-to-end test](image/tests/fontations.rs)

The same check boots the demo with a VirtIO-GPU device. The guest converts the indexed GPI presentation space into an XRGB8888 Sysmem collection and shows it on hardware overlay plane 0. The host checks both the text and the untouched primary frame immediately outside the plane.

<a id="векторная-графика-с-vello-cpu"></a>

## Vector graphics with Vello CPU

Guest applications can enable the feature `vello-cpu` in `dcpu32-programs`. The module `vello` provides the Vello CPU types for building a scene and converts the finished `Pixmap` with premultiplied RGBA to MONO1 for Hercules. The application outputs the frame via the Sysmem collection. For the guest architecture, the single-threaded mode `no_std` with `libm` and eight-bit rendering is chosen. [Vello CPU](https://docs.rs/vello_cpu/0.4.0/vello_cpu/) · [Guest example](programs/src/bin/vello-demo.rs) · [Sysmem](sysmem.md)

```sh
make -C os vello-check
```

This scenario runs `vello-demo` and checks on Hercules the filling of a curve, the overlap of shapes, and the background. [End-to-end test](image/tests/vello.rs)

<a id="семантика-gdi"></a>

## GDI semantics

The ROP2 table covers 16 Boolean operations on the pen and the destination. The ROP3 index encodes 256 operations on the brush, the source, and the destination. This is the behavior of a typed graphics API and also applies to bitmaps that remain in the process's memory. [Microsoft Windows 1.03 Programmer’s Reference](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf) · [SDK Update](../docs/win1_0/windows-1.03-sdk-update-1986.pdf) · [Microsoft ROP3 table](https://learn.microsoft.com/en-us/windows/win32/gdi/ternary-raster-operations)

The implemented functions are grouped below. State words and coordinates are computed on the application side, and frame output calls go through the file space.

| Group | Implemented interface |
| --- | --- |
| Bitmap and compatible DC | Drawing into a COLORREF surface with exchange format 1, 24, or 32 bits or into three EGA planes. One-bit Hercules and EGA DDBs are available for drawing directly into the packed buffer. Bit copies support exact partial byte transfer. Compatible bitmap, pixel eviction at `CreateDiscardableBitmap`, selection, nested locking, and DC saving |
| Device contexts | On-screen `CreateDC`, informational `CreateIC` without drawing, compatible DC by template, `GetDeviceCaps`, `GetNearestColor`, `DMColorInfo`, port parameters and explicit initialization, suspension and restoration of video output |
| Pens and brushes | Six pen styles for line segments, polylines, rectangles, and polygons. One-pixel strokes follow the CDMAGDA masks and preserve phase after clipping and at joints. Wide straight lines use the square and round caps of OEM GDI. Ellipses, rounded rectangles, arcs, and sectors use the inner and outer boundaries calculated from the physical pen width. Solid, hatched, and patterned brushes, indirect creation, `GetObject`, `EnumObjects` palettes for Hercules and EGA, and selection of standard objects |
| Coordinates | Eight `MapMode`, including physical units, window and viewport configuration, `LPtoDP` and `DPtoLP`, a separate DC origin on the surface, the current position, and relative coordinates of line segments |
| Regions | Rectangular, elliptical, and polygonal regions, Boolean operations, offset, application clipping and an independent visible area, a separate stack `SaveVisRgn` and `RestoreVisRgn`, `FillRgn`, `FrameRgn`, `PaintRgn`, `InvertRgn`, `EqualRgn`, `GetRgnBox` |
| Rasterization | `GetPixel`, `SetPixel`, `MoveTo`, `LineTo`, `LineDDA`, `Polyline`, `Rectangle`, `RoundRect`, `Ellipse`, `Arc`, `Pie`, `Polygon`, `FloodFill`, `PatBlt`, `BitBlt`, `StretchBlt` with modes `BLACKONWHITE`, `WHITEONBLACK`, and `COLORONCOLOR` |
| Fonts | Reading NE FON via POSIX or from a buffer, raster and vector FNT 1.0, directory, standard Hercules roles from the provided resources, `EnumFonts`, matching by `LOGFONT`, `TextOut`, metrics and string width, `GetContinuingTextExtent` |
| Metafiles | The native 32-bit DC records coordinate transformations, rasterization parameters, rectangles, ellipses, arcs, sectors, polylines, polygons, boundary fill, clipping, region operations, `PatBlt`, `BitBlt`, `StretchBlt`, `SetPixel`, `TextOut`, state saving, and selection of a pen, brush, or font. During playback, the physical scale determines the target DC. `GetMetaFile` reads the native format and Windows 1.01 OEM, preserves a snapshot of the file bytes, and allows it to be transferred between handles. The POSIX adapter publishes the complete file via `rename`. The OEM player supports these drawing operations and raster transfers with a Hercules or eight-color EGA source |
| Driver queues | `CreatePQ`, `InsertPQ`, `MinPQ`, `ExtractPQ`, `SizePQ`, `DeletePQ` with signed 32-bit keys and caller-side storage |
| Driver calls | `WordSet`, `RectStuff`, `ScanLR`, `DMScanLR`, `DMTranspose`, `EnumCallback`, `QueryAbort`, palette `Escape`. `BRUTE` passes typed `DM*` operations to the driver, and the native adapter applies them to the bitmap in pixel coordinates. [Driver dispatcher](gdi/src/driver_dispatch.rs) |
| Printing | Opening a job, pages, short records, operator confirmation, completion and cancellation. Managing the job and bands via standard commands `Escape`. The POSIX adapter publishes a whole PBM file when printing a multi-page metafile. `GetSpoolJob` registers the manager, enumerates and updates ports. `QueryJob` checks the descriptor and reports accepted or pending print bytes. [Print queue](gdi/src/spool.rs) · [POSIX print adapter](programs/src/gdi_spool.rs) |

`GSV` accepts 15 selectors used by the DC read functions in Windows 1.01 OEM. `gsv_selector` returns `StateValue` with a 32-bit number, a color, or a pair of signed 32-bit coordinates. For an unknown code it returns `InvalidParameter`. [GSV selectors](gdi/src/dc.rs)

`Death` and `Resurrection` trigger a mode change through the driver port. `Resurrection` saves the descriptor and settings of the screen DC, reinitializes its Hercules raster and enables drawing. The mode switch and initial VRAM values were verified against `CDMAGDA.DRV` from Windows 1.01 CompuData OEM. [DC lifecycle](gdi/src/lifecycle.rs) · [Hercules register switching](user/src/bin/hgc-server.rs)

The pen and brush are stored in the native metafile by value, including colors, hatch and a 8×8 raster pattern. For the font, `LOGFONT` or the role of a standard font is recorded. The target DC selects the font from its own catalog. The original handles can be freed after the record is closed. The player restores the pen, brush and font of the calling DC and frees temporary objects, including on the error path.

`FillRgn`, `FrameRgn`, `PaintRgn`, `InvertRgn` and `SelectClipRgn` save the region coordinates at the time of the call. `FillRgn` and `FrameRgn` save the definition of their brush. Intersection, exclusion and clipping offset are applied during playback to the target DC. An empty clipping region and a clipping reset are recorded separately.

The native records `BitBlt` and `StretchBlt` store the pixels of the intersection of the source rectangle with the bitmap and the background color of the source color DC. Old records use a white background by default. Full coordinates preserve the reflection and scaling phase during clipping. On self-copy, the source is read from the target DC at playback time. `play_metafile_with_scratch` accepts a buffer for overlapping areas during scaling and reflection, like a regular `stretch_blt`.

For Hercules and EGA, `StretchBlt` rounds the interval boundaries, while `COLORONCOLOR` takes the last pixel of the interval when compressing. When transferring a monochrome raster to a color DC, the compression mode first combines the bits, then selects the text or background color. The OEM metafile stores the first pixel read for the source's reverse pass. The native source rectangle is defined by half-open boundaries. In DOSBox-X, selecting a foreign DDB before a pass with a negative source height changed the first row in 11 out of 18 spaces. The native pass applies the same boundary calculation to it as to the other rows. [Scaling reference](gdi/tests/fixtures/win101-oem-stretch-phase.bin) · [OEM metafile with reflection](gdi/tests/fixtures/win101-oem-signed-stretch.met)

With a negative destination extent, OEM starts scaling from the excluded top boundary of the temporary raster. On the reflected axis, half interval boundaries are rounded toward the smaller offset. When compressing or stretching rows and columns, this changes the sampling within the rectangle. For the last row or column, `COLORONCOLOR` of the native raster uses the black source pixel. With equal signed sizes, native copying preserves the relative position of pixels. [Reference for negative destination extents](gdi/tests/fixtures/win101-oem-stretch-negative-destination.bin)

When transferring from a color DC to a monochrome one, scaling works with the source colors. The result becomes a white bit when it matches the background color of the source DC. For the reverse transfer, the white and black bits are replaced by the background and text colors of the target DC. In the references, `EGAHIRES.DRV` compares pixels in the given rectangles. The native record is limited by these boundaries and by the DC clipping. [54 of transfer from EGA](gdi/tests/fixtures/win101-oem-ega-stretch-to-mono.bin) · [9 of transfers to EGA](gdi/tests/fixtures/win101-oem-mono-stretch-to-ega.bin) · [Microsoft Windows 1.03 SDK, pp. 116–119](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

In the OEM metafile, `06FF` contains a region with bands and intervals, and `012D` selects an object by index. If it is a region, it is applied as clipping. `FillRgn` and `FrameRgn` reference a separate brush. The metafile in the test was recorded by the original Windows 1.01 CompuData OEM in DOSBox-X and contains a compound region, a frame, an inversion, a pen selection, a solid brush and a monochrome raster brush. [Test metafile](gdi/tests/fixtures/win101-oem-region.met)

The raster brush record `01F9` contains the row stride and the size of one plane. The player selects the source 8×8 pixels from a single-plane or three-plane DDB. The original GDI recorded a color brush on the `EGAHIRES.DRV` driver. Direct `PatBlt` and playback produced identical R, G and B planes. On a monochrome surface, a color brush keeps only white pixels regardless of the target DC's background. [OEM metafile with a color brush](gdi/tests/fixtures/win101-oem-ega-pattern.met)

The OEM transfers `0922` and `0B23` read the embedded single-plane Hercules DDB or the three-plane DDB of the eight-color EGA. The R, G and B planes follow sequentially, as in `Pixel` of the original `EGAHIRES.DRV`. The compact record uses the target DC for self-copy. The decoder limits reading to the row data and validates the structure of all records before outputting the first pixel. The monochrome test file was recorded by the original GDI in DOSBox-X. The color test was assembled according to the OEM format with values that distinguish the order of rows and planes. [Monochrome test](gdi/tests/fixtures/win101-oem-transfer.met) · [Color test](gdi/tests/fixtures/win101-ega-transfer.met)

OEM metafiles with text read the 50-byte `LOGFONT` from `02FB`, the object selection `012D`, `TextOut` and the interval parameters `0108` and `020A`. The test file was recorded by the original Windows 1.01 CompuData OEM in DOSBox-X. The bytes after the font name terminator are zeroed. The destination selects a synthetic test `Probe` with a known glyph shape. [Test metafile](gdi/tests/fixtures/win101-oem-font.met)

`AddFontResource` accepts a path to an NE module via POSIX or the bytes of an already loaded module via `add_font_module`. Both forms return the number of fonts and add the resource to the shared 9P catalog. The application sets the cache memory via `set_session_font_storage` and updates the catalog with a call to `refresh_session_fonts` at startup and after changes. Each re-registration requires a call to `RemoveFontResource`. After the last removal, new implementations exclude the resource, and the selected logical font retains its data until the object is deleted. A standalone FNT is available through the library API for loading from a buffer. [File adapter](programs/src/gdi_files.rs) · [Guest scenario](programs/src/bin/gdi-demo.rs) · [Microsoft Windows 1.03 SDK, pp. 207–208](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

`CreateFont` and `CreateFontIndirect` accept two independent 32-bit angles in tenths of a degree. `escapement` rotates the character origin line counterclockwise, and `orientation` rotates raster and vector glyphs around the origin of each cell. Output applies the DC transform and clipping to glyphs, background and decoration lines. `GetTextExtent` returns the string length and the cell height before rotation. Native and OEM metafiles store both angles. [Microsoft Windows 1.03 SDK, LOGFONT](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf) · [Record of two angles from Windows 1.01 CompuData OEM](gdi/tests/fixtures/win101-oem-rotated-font.met)

`DMStrBlt` via `BRUTE` uses pixel coordinates and the selected font. Measurement continues the distribution of the spacing interval across successive calls. Output preserves the alignment remainder and leaves the raster separator character without strokes while alignment is enabled. The call rectangle is intersected with the DC clipping. An empty string leaves the raster and state unchanged. [Driver adapter](gdi/src/driver_dispatch.rs) · [Guest call](programs/src/bin/gdi-demo.rs)

`DMOutput` accepts the original CDMAGDA codes 4 for a scanline and 18 for a polyline. The scanline passes the row number and intervals with an excluded right boundary. The polyline uses absolute coordinates and a physical one-pixel pen. The remaining OEM codes return an error. The typed adapter also provides software polygons, rectangles and ellipses. [Driver adapter](gdi/src/driver_dispatch.rs)

`DMRealizeObject` produces a physical pen with a style and color, and for CDMAGDA a brush with eight monochrome rows. The implementation accounts for the pattern position, hatch masks and OEM halftone fills. `DMOutput` accepts these values directly. A request for the size of a physical object returns 8 bytes for a pen, 12 for a brush and 0 for a font, since CDMAGDA does not implement hardware fonts. [Physical objects and their verification](gdi/src/driver_dispatch.rs)

The original Windows GDI 1.01 CompuData records `ScaleWindowExt` with code `0400`. The native player accepts this code and `0410`, which the original OEM player executes via a GDI export with ordinal 16. [Metafile with code 0410](gdi/tests/fixtures/win101-oem-scale-window.met) · [Curves and transforms](gdi/tests/fixtures/win101-oem-shapes.met)

For `Polygon` and `Polyline`, OEM stores the number of vertices and pairs of signed 16-bit coordinates. In the native format, the count and coordinates each occupy 32 bits. Both formats reproduce `FloodFill` via `play_metafile_with_scratch`. The buffer requires one word per pixel of the target bitmap for the queue and one word per every 32 pixels for visit marks. If the buffer is insufficient, the fill itself does not change pixels. [Polylines and polygons](gdi/tests/fixtures/win101-oem-path.met) · [Fill](gdi/tests/fixtures/win101-oem-flood.met)

`EnumObjects` and `DMEnumObj` select the palette according to the DC raster format. For EGA, 40 pens, 125 solid logical brushes with five levels per component and 48 hatched brushes are enumerated. For Hercules, 10 pens and 17 brushes are produced. Native RGB preserves this set of default standard brushes and pens. The EGA order is verified against each callback call of the original `EGAHIRES.DRV` in DOSBox-X. [OEM object record](gdi/tests/fixtures/win101-oem-ega-objects.bin)

On a one-bit surface, `Ellipse` and `RoundRect` build a thin outline from four quarters. The mask phase accounts for the physical length of the Hercules horizontal, vertical and diagonal step. The calculation skips invisible contour rows, preserving the phase during clipping and large 32-bit coordinates. The checks compare solid, dashed and dotted pens, an opaque background and a fill against the pixels of the original Windows 1.01 OEM. [OEM outlines](gdi/tests/fixtures/win101-oem-curve-outlines.bin) · [OEM fill and small sizes](gdi/tests/fixtures/win101-oem-filled-curves.bin)

A wide pen on a one-bit surface uses the outer scan intervals and the inner fill interval. The previous row of the outer contour bounds the inner interval. The OEM set checks the outline and fill for pens of width 3, 4 and 5. [Wide OEM curves](gdi/tests/fixtures/win101-oem-wide-curves.bin)

EGA three-plane surfaces use the step lengths 38, 48 and 61 and the mask bit period 122. The phase reference was recorded in Windows 1.01 OEM with these constants in the CDMAGDA rasterizer. The test compares it with each color plane of the native EGA. For RGB without a hardware profile, one pixel continues the mask by one step, as on a straight segment. On Hercules and EGA, a fill without a pen uses the width of the previous contour row. [EGA phase reference](gdi/tests/fixtures/win101-ega-curve-phase.bin) · [OEM fill without a pen](gdi/tests/fixtures/win101-oem-null-pen-curves.bin)

`Arc` and `Pie` use the outer outline and inner fill intervals on Hercules and EGA surfaces. Within the OEM device range, rays are projected onto the top row of the ellipse, and integer steps determine the stroke boundaries on each row. The choice and order of intervals depend on the traversal direction. 400 Hercules shapes were verified against Windows 1.01 OEM, including a fill with a zero pen, XOR with a brush, and shapes one or two pixels high. In the verified cases, OEM draws dashed and dotted pens as a solid line for `Arc` and `Pie`. For device coordinates outside the range, OEM uses the general 32-bit geometry. [Sector rasterizer](gdi/src/sector_scanlines.rs) · [OEM slanted sectors](gdi/tests/fixtures/win101-oem-oblique-sectors.bin) · [OEM wide arc ends](gdi/tests/fixtures/win101-oem-wide-arc-ends.bin)

When the vertical rays coincide, `Pie` draws a diameter with the width of the physical pen. For an even width, the extra column lies to the left of the center. The test verifies 18 Hercules contours and three filled sectors and checks that the XOR at the junction of the diameter with the outline is applied once. [OEM vertical diameters](gdi/tests/fixtures/win101-oem-pie-vertical-diameters.bin)

For coinciding horizontal rays with a physical pen height of one pixel, the order of projections determines whether the full contour is drawn or only the portion on the ray's side. The halves of the diameter `Pie` lie on adjacent rows. With a zero pen, the fill leaves these pixels empty. The test verifies 52 Hercules shapes, including an ellipse with negative coordinates. [OEM horizontal rays](gdi/tests/fixtures/win101-oem-horizontal-sector-rays.bin)

With an odd physical height of a wide pen, the upper half of the horizontal diameter uses the outer ellipse interval, and the lower half uses the inner one. An even ellipse height yields a second central row. The calculation of inner intervals preserves the modulus of a negative horizontal radius if the pen is wider than the shape. One test verifies 96 Hercules shapes, including narrow ellipses and filled sectors. [OEM wide horizontal rays](gdi/tests/fixtures/win101-oem-wide-horizontal-rays.bin)

With an even physical height of a wide pen, the stroke boundaries on the horizontal depend on the integer projections of both rays. On the reflected bottom row, `Pie` produces the left contour edge, the stroke and the right contour edge in order. The native pass repeats the rounding and merging of these intervals within the OEM coordinate range, and for large device coordinates uses the general 32-bit geometry. The test verifies 216 Hercules shapes with short and full traversals, clipping at the bitmap edge and various ratios of pen thickness to diameter. [Reference for even pen heights](gdi/tests/fixtures/win101-oem-even-horizontal-rays.bin)

In both formats, `Escape` stores the code, length and input bytes. `play_metafile_with_driver` passes them to the target DC's driver. There is no output buffer during playback. `escape_raw_with_driver` performs a direct call with an optional output buffer. The built-in Hercules implements the fixed CDMAGDA color table. [Driver port](gdi/src/escape.rs) · [OEM metafile](gdi/tests/fixtures/win101-oem-escape.met)

Before each record of a native or OEM metafile, `PlayMetaFile` calls the target DC's abort procedure with status `0`. A point `SetPixel` and a start point `FloodFill` outside the visible area are skipped, and the player continues with the next record. If the abort procedure fails, playback returns `Aborted`, frees temporary objects and preserves the pixels already drawn. The print adapter cancels the open job. The metafile handle remains usable for the next run. [Player](gdi/src/metafile/native.rs) · [OEM metafile for clipping verification](gdi/tests/fixtures/win101-oem-clipped-drawing.met)

The named variant `CreateMetaFile` and `CloseMetaFile` is available via `record_file_metafile`. The POSIX adapter opens a temporary file in the same directory before drawing begins, and after the DC is successfully closed it publishes the complete stream via `rename` and returns the metafile handle. If closing fails, the temporary file is deleted and the version at the target path is preserved. [File adapter](programs/src/gdi_files.rs)

`Printer` connects the printer DC to the print queue. `STARTDOC` opens a job, `NEWFRAME` finishes the current page, `NEXTBAND` returns the 32-bit coordinates of the next band and an empty rectangle at the end of the page. `ENDDOC` publishes the job, and `ABORTDOC` cancels it. When called directly, `Printer::escape` takes the `SETABORTPROC` procedure into account before sending a page, flushing the buffer, or ending the job. The page size, print offset, and scale are set by the printer profile. [Print driver](gdi/src/spool/printer.rs) · [Microsoft Windows 1.03 SDK, section 3.11](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

`print_pbm_metafile` replays a document from a native or OEM metafile. `STARTDOC` prepares the raster, `NEWFRAME` sends it in bands of the set height and clears the surface for the next page, `ENDDOC` publishes the file via POSIX. The page is drawn before slicing, so wraps between bands preserve the original pixels. The encoder requires a buffer for one row. Applications that manage pages and bands themselves use `Printer::escape` and `write_pbm_page` or pass their own bytes to the driver. [Raster adapter](programs/src/gdi_spool.rs) · [PBM format](https://netpbm.sourceforge.net/doc/pbm.html)

The end-to-end test prints two pages from native and original OEM metafiles, compares their bytes, and verifies that the published file is preserved after cancellation and after a stream without `ENDDOC`. For the `LPT1:` destination, the queue stores the application-generated bytes in an open unnamed temporary file. `FLUSHOUTPUT` leaves the data in the queue, `ABORTDOC` releases it, and `ENDDOC` sends the stream via `/dev/lpt1`. The test compares all bytes received by the parallel port and verifies that there is no output before the job completes. [OEM print metafile](gdi/tests/fixtures/win101-oem-print.met) · [POSIX queue adapter](programs/src/gdi_spool.rs)

`CreateBitmap` and `CreateBitmapIndirect` create a DDB in the application's byte buffer. The first calculates the aligned row stride, the second accepts it in the descriptor. Both copy the optional source bytes along with the alignment and, when the width or height is zero, return the shared monochrome bitmap 1×1, as OEM does. `BitmapBits`, `GetBitmapBits`, and `SetBitmapBits` transfer a prefix of up to `stride × height × planes`. [Format and transfers](gdi/src/objects.rs) · [Microsoft Windows 1.03 SDK, pp. 131–132](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

The DC draws directly into a single-plane Hercules or three-plane EGA DDB, changing only the visible bits. For EGA, each plane uses the most significant bit of the corresponding color component, as in the driver's `ColorInfo`. A compatible bitmap inherits the number of planes and the depth. [Surface access](gdi/src/surface.rs)

All 176 named exports of Windows 1.01 CompuData OEM have entry points with 32-bit types in the [export table](gdi-exports.tsv). `PlayMetaFile` replays the OEM-format commands corresponding to the 44 operations from the 3.2 SDK table, including `Escape` via the device port. The decoder validates record boundaries and object references before output. The supported OEM markup uses an 14-byte header and 16-bit record lengths. [Player](gdi/src/metafile/legacy_playback.rs) · [Microsoft Windows 1.03 SDK, section 3.10](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

`InquireVisRgn` returns the handle of the region owned by the DC. `SelectVisRgn` copies the contents into the current object and saves its handle. `SaveVisRgn` installs a temporary copy, and `RestoreVisRgn` restores the previous handle and frees the copy. The region is accessible through the usual region operations. Its lifetime is managed by the DC.

`UnrealizeObject` resets the remembered pattern phases of a free non-standard brush. The next brush selection or region fill uses the pattern origin set in the DC. For Hercules, the origin is specified in surface coordinates, and hatching uses the `CDMAGDA.DRV` masks and remembers a separate phase for each physical background color. `SetBkColor` switches the phase of the selected hatched brush when the physical color changes.

`SetEnvironment` returns the number of bytes written or `-1` on deletion per the SDK contract. OEM returned a success flag.

`CreateDiscardableBitmap` creates a DDB in the format of the specified DC. If the buffer is insufficient, the application requests suitable storage via `reclaim_packed_bitmap_storage`. Selected bitmaps and references from saved or locked DCs hold memory. After eviction, selection, reading bits, and `GetObject` return an error, as in OEM. Native `DeleteObject` frees the record of the evicted object, for which Windows 1.01 OEM returned zero. [Bitmap lifecycle](gdi/src/object_lifecycle.rs) · [Guest check with printing](programs/src/bin/gdi-demo.rs)

`GDIInitApp` requests 4096 bytes with the `LMEM_MOVEABLE | LMEM_ZEROINIT` flags and immediately frees the block on success, like the 152 export in OEM. The guest example tests out-of-memory, zeroing of the block, and reuse of the buffer before Hercules output. [Export](gdi/src/call_frame.rs) · [Guest launch](programs/src/bin/gdi-demo.rs)

The library supports up to eight DCs and up to 320 rectangles per composite region. The example stores an instance of `Gdi` in the guest's static memory so that the region tables and clipping copies do not occupy its stack. Native applications are rebuilt for DCPU-32 with this API. Running original Windows binaries requires a separate x86, DOS, and Win16 environment.

The native queue preserves pending items during compaction after removal. In OEM, this combination of operations could return an already-removed item and lose a pending one. The sort mode is stored separately from the key, so the key `0x4000` is accessible on par with other `i32` values.
