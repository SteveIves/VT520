# Character sets

What the core can designate (SCS, `ESC ( ) * +` for 94-character sets, `ESC - . /` for 96-character
sets) and how glyphs are chosen.

## Implemented

| Designator | Set | Notes |
|---|---|---|
| `B` | US ASCII | |
| `0` | DEC Special Graphics | |
| `A` (94) | U.K. NRCS | |
| `%5`, `<` | DEC Supplemental | `<` is the user-preferred set (DECAUPSS) |
| `>` | DEC Technical | **table reconstructed, not from the manual** (it is only a figure there): `TODO(verify)` |
| `5` `C` | Finnish NRCS | |
| `R` | French NRCS | |
| `9` `Q` | French Canadian NRCS | |
| `K` | German NRCS | |
| `Y` | Italian NRCS | |
| `` ` `` `E` `6` | Norwegian/Danish NRCS | |
| `%6` | Portuguese NRCS | |
| `Z` | Spanish NRCS | |
| `7` `H` | Swedish NRCS | |
| `=` | Swiss NRCS | |
| `%=` | Hebrew NRCS | letters mapped 0x60..0x7A to alef..tav: `TODO(verify)` |
| `A` `B` `F` `H` `L` `M` (96) | ISO Latin-1, Latin-2, Greek, Hebrew, Latin/Cyrillic, Latin-5 | standard ISO 8859 tables |
| any `Dscs` loaded with DECDLD | soft sets (DRCS) | bitmap per cell; see below |

The NRCS replacement tables are the DEC STD 070 ones as published for the VT220 family. The manual
lists the designators (Table 5-14) but shows the tables themselves only as figures, so they could not
be checked against it here.

NRCS designations are honoured in any mode. On a VT520 DECNRCM only chooses between the 7-bit and
8-bit default sets; whether a real terminal ignores `ESC ( R` in multinational mode is not stated.

## Not implemented

DEC Greek (`"?`), DEC Hebrew (`"4`), DEC Turkish (`%0`), DEC Cyrillic (`&4`), and the Turkish (`%2`),
Greek (`">`), Russian (`&5`) and SCS (`%3`) NRCS. The manual gives their tables only as figures. A
designation of one of these is ignored (the previous set stays). Needs a transcription from the figures
(or a real terminal) to finish.

## Soft character sets (DRCS)

DECDLD loads sixel patterns into font buffers (`drcs.rs`). Cells that show a soft character hold a
private-use code point (`charset::DRCS_BASE + set * 128 + position`). The renderer asks
`Terminal::drcs_glyph(ch)`:

- `Some(glyph)`: draw the bitmap (`Glyph::pixel(x, y)`);
- `None`: the character is undefined for the current screen size; draw a reverse question mark, as the
  manual says.

The variant is chosen from the screen size (Pss: 80/132 columns by 24/36/48 lines). The manual's
`Pu` (text versus full-cell) only affects how the terminal spaces and centres characters; the core stores
the bitmap as sent, and centring is a renderer matter. `DECDLDA` is accepted and reported but does not yet
limit the number of sets.

## Printer character set

Print functions send each cell's code (Latin-1 range) or `?`. The ProPrinter set (DECSPPCS) and printer
type (DECSPRTT) are not modelled. `TODO(verify)`.
