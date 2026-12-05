English · [Русский](hgc.ru.md) · [简体中文](hgc.zh-Hans.md) · [日本語](hgc.ja.md)

# Hercules Graphics Card GB101

<a id="запуск"></a>

## Running

Install the SDL3 development library for the host, then build and run the example.

```sh
cargo build --locked --features sdl3
target/debug/dcpu32 asm examples/hgc.s /tmp/hgc.dcpu
target/debug/dcpu32 run /tmp/hgc.dcpu --hgc
```

The [example](../examples/hgc.s) programs 6845 and draws a border and a diagonal through four VRAM banks. The window is scaled with the proportions 4:3, a black border at the edges, and raster rendering without smoothing. The amber palette displays three signal levels. After HALT, the frame remains visible. Enter, Esc, or closing the window ends the session. Input to the guest can be supplied via the UART by launching with `--console`. For repeatable time sequences, use `--events FILE` with `--hgc`.

In the library scenario, `Board::attach_hgc()` installs the card. `Board::hgc()` provides access to its raster without a window and SDL3. The execution sequence passes through the [CLI assembly point](../src/main.rs), [board MMIO](../crates/adapters/src/board.rs), [card registers](../crates/hgc/src/lib.rs), and [raster construction](../crates/hgc/src/raster.rs).

<a id="адреса-и-регистры"></a>

## Addresses and registers

The historical port `p` corresponds to the word `0xffff4000 + 4 × (p − 0x3b0)`. The port value is in the low byte. The upper bits of a write must be zero. Video memory starts at `0xfffe0000` and supports aligned reads and writes of 8, 16, and 32 bits in little-endian. For the guest driver in U, the kernel maps the required pages with R/W permissions and without X.

Window input is serviced by the DCPU-32 board. Reading a word at `0xffff4100` extracts the oldest record. In a keyboard record, the bytes from low to high contain the virtual key, the PC scan code with the release bit, the Shift and Ctrl flags, then zero. For the mouse, bit 31 equals one. Bits 0–9 contain X, 10–18 contain Y, 19–21 encode movement (0), press and release of the left (1–2), right (3–4), or middle (5–6) button. Bits 22–24 contain the states of these buttons. An empty queue returns zero. The board stores up to 30 records and merges consecutive movements. On overflow, the board stores the last movement separately and places it at the tail after a record is read. New key and button transitions are rejected on overflow. The interrupt request bit 4 remains set until the queue is emptied. The register page is available to the guest graphics service. [Board implementation](../crates/adapters/src/board.rs) · [USER routing](../os/win-user.md)

Reading a word at `0xffff4104` returns 1 when a Hercules card with a virtual pointer is installed and 0 without it. It is available before the first mouse event. Writing a word at `0xffff4104` requests cursor movement in the SDL3 window. The low 16 bits carry X (0–719), the high bits carry Y (0–347). The board stores the last request until the monitor reads it. The write itself does not create an input event and does not raise an IRQ. The monitor translates the coordinates into the current visible area and applies the request when the mouse has focus. Host cursor movement depends on the capabilities of the window system. [Wayland limitations](https://wiki.libsdl.org/SDL3/README-wayland)

| Port | Offset | Access | Purpose |
| --- | --- | --- | --- |
| `3B0/2/4/6` | `0x00/08/10/18` | RW | Index of register 6845, low 5 bits |
| `3B1/3/5/7` | `0x04/0c/14/1c` | RW | Data of the selected register 6845. R14–15 are read and written, R16–17 contain the light pen address and are read-only. R0–13 are programmed by writing, and on read return 0 |
| `3B8` | `0x20` | W | Bit 1 selects graphics, 3 enables video, 5 enables text blinking, 7 selects page 1 |
| `3B9` | `0x24` | W | Sets the light pen flag and latches the beam address when the flag transitions to 1 |
| `3BA` | `0x28` | R | Bit 0 HSYNC, 1 light pen flag, 3 current dot signal, 7 inverted VSYNC |
| `3BB` | `0x2c` | W | Resets the light pen flag |
| `3BC` | `0x30` | RW | Printer data latch |
| `3BD` | `0x34` | R | Printer status |
| `3BE` | `0x38` | RW | Printer control, bit 4 enables IRQ |
| `3BF` | `0x3c` | W | Bit 0 enables setting the graphics mode, bit 1 opens page 1 to the CPU and enables its selection in `3B8` |

On cold start, zero CRTC, mode, configuration, and VRAM are set. The guest driver loads the scan table and enables video. Configuration bit 0 switches the size of the addressable bank from a 4 KiB mirror to the full card window. Configuration bit 1 controls decoding of the second half of the window. Clearing the enable forbids future setting of the bit in `3B8`; the current latch state is preserved until an explicit clear. Page selection determines the output; the CPU addresses both available halves directly.

<a id="режимы-и-время"></a>

## Modes and timing

- In text mode, one character consists of a CP437 byte and an attribute byte. The GB101 table gives 80×25 character cells 9×14. The ninth column repeats the most significant bit for codes `C0..DF`. Attributes control brightness, underline, inverse, blank and blink. The CRTC sets the cursor shape and address and the start scroll address.
- In graphics mode, the GB101 table gives 720×348 dots. Each of the two pages contains 32 KiB. Within a page, the dot offset `(x, y)` is `0x2000 × (y % 4) + 90 × (y / 4) + x / 8`, the bit is `7 − x % 8`. The division is integer. Page 1 starts at `0xfffe8000`.
- Time changes at `TICK`. One character clock takes 9/16 µs in text mode and 1 µs in graphics mode. HSYNC follows registers 6845, VSYNC lasts 16 lines. A frame is built from the current VRAM, registers and blink phase. SDL3 updates the image independently of the guest polling the status.

<a id="параллельный-порт"></a>

## Parallel port

The virtual printer accepts the current byte `3BC` when bit 0 of port `3BE` transitions from 0 to 1, if the printer is selected, INIT is released and the previous transfer has completed. During the first 5 µs, `3BD` shows BUSY, for the next 5 µs it holds ACK at zero. When ACK is released, if enabled in `3BE`, the board latches an IRQ in bit 3. Writing bit 3 to IRQ_ACK acknowledges the request. `--hgc-printer NEW_FILE` writes the received bytes to a new file.

The model targets DCPU-32 guest programs and the observable behavior of the original Hercules GB101. The monitor shows a digital raster in a single frame, and the virtual printer delays are fixed. [GB101 manual](https://www.dosdays.co.uk/media/hercules/hgc/GB101_Owners-Manual_text.pdf) · [MC6845](https://bitsavers.trailing-edge.com/components/motorola/_dataSheets/6845.pdf) · [Font data](../crates/hgc/assets/FONT.md)
