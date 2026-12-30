#!/usr/bin/env python3
"""Imports Telegram's emoji pictures from a Telegram Desktop checkout.

Telegram Desktop ships its emoji as sprite sheets
(`Telegram/Resources/emoji/emoji_N.webp`: 32 columns of 72 px cells, 16 rows a
sheet). Which emoji sits in which cell is decided by its code generator
(`codegen/emoji/data.cpp`) from `lib_ui/emoji.txt`; this script repeats that
computation, cuts the sheets into cells and writes

  data/resources/emoji/telegram-emoji.pack   one file, every cell encoded on
                                             its own, so that showing an emoji
                                             decodes 72x72 px and nothing else
  src/utils/telegram_emoji/table.rs          emoji sequence -> cell number

Nothing here runs at build time and nothing is downloaded: the outputs are
committed. Run it again after Telegram Desktop adds emoji:

  git clone --depth 1 --recurse-submodules --shallow-submodules \\
      https://github.com/telegramdesktop/tdesktop
  build-aux/import-telegram-emoji.py tdesktop

(only `Telegram/Resources/emoji`, `Telegram/lib_ui/emoji.txt` and
`Telegram/codegen/codegen/emoji/data_old.cpp` are read; `--emoji-txt` and
`--data-old` point at them when they live elsewhere). Needs Pillow with WebP.

The pack: "SZEP", u32 version (1), u32 cell side in pixels, u32 count, then
count + 1 u32 offsets from the start of the file, then the cells, each a
complete WebP file. All integers little-endian.
"""

import argparse
import io
import re
import struct
import sys
from pathlib import Path

POSTFIX = 0xFE0F
JOINER = 0x200D
COLORS = [0x1F3FB, 0x1F3FC, 0x1F3FD, 0x1F3FE, 0x1F3FF]
COLOR_MASK = COLORS[0]

# generator.cpp: kEmojiInRow, kEmojiRowsInFile, kEmojiSize.
COLUMNS = 32
ROWS_PER_SHEET = 16
CELL = 72

# data.cpp: PostfixRequired. These are emoji only when U+FE0F follows.
POSTFIX_REQUIRED = [(0x2122,), (0xA9,), (0xAE,)]
# data.cpp: FlagAliases (sent sequence -> the flag that is drawn for it).
FLAG_ALIASES = [((0x1F1E8, 0x1F1F5), (0x1F1EB, 0x1F1F7))]


def fail(message):
    sys.exit(f"import-telegram-emoji: {message}")


# --- data_read.cpp -----------------------------------------------------------


def read_strings(line):
    """One line of emoji.txt: comma separated, each entry quoted."""
    result = []
    for entry in line.split(","):
        start = entry.find('"')
        end = entry.find('"', start + 1)
        if start >= 0 and (end < 0 or entry.find('"', end + 1) >= 0):
            fail(f"expected one quoted emoji per entry: {entry!r}")
        if start >= 0 and end > start + 1:
            result.append(entry[start + 1 : end])
    return result


def read_file(path):
    """sections (split by a run of '-' or '=') > parts (blank line) > lines."""
    text = path.read_text(encoding="utf-8").replace("\r\n", "\n")
    sections = []
    for section in re.split(r"-{8,}|={8,}", text):
        parts = []
        for part in section.split("\n\n"):
            lines = [read_strings(line) for line in part.split("\n")]
            lines = [line for line in lines if line]
            if lines:
                parts.append(lines)
        if parts:
            sections.append(parts)
    return sections


def input_id(emoji):
    return tuple(ord(char) for char in emoji)


def find_colored_line(file, colored):
    for part in file[0]:
        for line in part:
            if line[0] == colored:
                return line
    fail(f"colored emoji not found: {colored}")


def read_data(path):
    file = read_file(path)
    if len(file) < 3 or len(file[0]) != 8 or len(file[1]) > 8:
        fail("unexpected layout of emoji.txt")
    data = {"colored": [], "double": [], "categories": [], "other": []}
    for line in file[2][0]:
        for string in line:
            colored = find_colored_line(file, string)
            if len(colored) != 6:
                fail(f"wrong simple colored emoji: {string}")
            data["colored"].append(input_id(colored[1]))
    if len(file[2]) > 1:
        for line in file[2][1]:
            for string in line:
                colored = find_colored_line(file, string)
                if len(colored) != 26:
                    fail(f"wrong double colored emoji: {string}")
                data["double"].append(tuple(input_id(s) for s in colored[:3]))
    used = 0
    for section in file[0]:
        first = section[0][0]
        replaced = next((part for part in file[1] if part[0][0] == first), None)
        if replaced is not None:
            used += 1
        category = [
            input_id(string) for line in (replaced or section) for string in line
        ]
        # InputData has seven categories: the eighth part joins the seventh.
        if len(data["categories"]) < 7:
            data["categories"].append(category)
        else:
            data["categories"][-1].extend(category)
    if used != len(file[1]):
        fail("could not use some non-colored section replacements")
    if len(file) > 3:
        for part in file[3]:
            for line in part:
                data["other"].extend(input_id(string) for string in line)
    return data


def read_data_old(path):
    """The `.colored` tables of GetDataOld1/2 in data_old.cpp.

    Only those can add aliases; the old categories are a consistency check of
    the generator and do not change the result.
    """
    text = path.read_text(encoding="utf-8")
    result = []
    for block in re.findall(r"\.colored = \{(.*?)\n\t\t\},", text, re.S):
        rows = []
        for row in re.findall(r"^ \{([^}]*)\},$", block, re.M):
            ids = []
            for value in re.findall(r"0x([0-9A-Fa-f]+)U", row):
                code = int(value, 16)
                if code > 0xFFFF:
                    # A surrogate pair packed in one integer.
                    high, low = code >> 16, code & 0xFFFF
                    code = 0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)
                ids.append(code)
            rows.append(tuple(ids))
        result.append(rows)
    if len(result) != 2 or not all(result):
        fail("unexpected layout of data_old.cpp")
    return result


# --- data.cpp ----------------------------------------------------------------


def bare(ids):
    return tuple(code for code in ids if code != POSTFIX)


class Builder:
    def __init__(self, data, old_colored):
        self.list = []  # (id with its U+FE0F as drawn, bare id)
        self.map = {}  # bare id -> cell
        self.postfix_required = set()
        self.categories = []
        self.aliases = {}  # bare id -> [bare alias]
        self.aliases_added = set()
        self.variated = self.fill_variated(data)
        self.double = self.fill_double_variated(data)
        self.old_aliases(data, old_colored)
        for category in data["categories"]:
            self.append_category(category)
        self.append_category(data["other"])
        missing = set(self.aliases) - self.aliases_added
        if missing:
            fail(f"aliases of emoji that are not in the list: {missing}")

    def add_alias(self, original, aliased):
        aliases = self.aliases.setdefault(original, [])
        if aliased not in aliases:
            aliases.append(aliased)

    def fill_variated(self, data):
        result = set()
        for row in data["colored"]:
            if len(row) < 2 or row[1] != COLOR_MASK or COLOR_MASK in row[2:]:
                fail("colour code must be at index 1 of a colored emoji")
            result.add(bare(row[:1] + row[2:]))
        return result

    def fill_double_variated(self, data):
        result = {}
        for original, same, different in data["double"]:
            if same.count(COLOR_MASK) == 1:
                # same: the original with the colour after its base.
                if same[1] != COLOR_MASK or same[:1] + same[2:] != original:
                    fail("same-tone emoji does not match its original")
                joiners = different.count(JOINER)
                if not (
                    (len(different) == 5 and joiners == 1 and different[2] == JOINER)
                    or (len(different) >= 7 and joiners == 2)
                ):
                    fail("unknown form of a double colored emoji")
                for color in COLORS:
                    same_colored = bare(same[:1] + (color,) + same[2:])
                    different_colored = bare(
                        tuple(color if c in COLORS[:2] else c for c in different)
                    )
                    self.add_alias(same_colored, different_colored)
            else:
                copy = different[:-1] + (COLORS[0],)
                if (
                    len(different) < 7
                    or different[1] != COLORS[0]
                    or different[-1] != COLORS[1]
                    or copy != same
                ):
                    fail("bad double colored emoji")
                if len(original) == 1:
                    for color in COLORS:
                        self.add_alias(
                            bare(original + (color,)),
                            bare(tuple(color if c == COLOR_MASK else c for c in same)),
                        )
            template = (original[0], COLOR_MASK) if len(original) == 1 else same
            result[bare(original)] = (template, different)
        return result

    def old_aliases(self, data, old_colored):
        """CheckOldInCurrent: an old colored emoji that now exists only with a
        gender sign keeps working without one."""
        genders = (0x2640, 0x2642)
        for old in old_colored:
            for row in old:
                if row in data["colored"]:
                    continue
                other = next(
                    (
                        index
                        for index, gender in enumerate(genders)
                        if row + (JOINER, gender, POSTFIX) in old
                    ),
                    None,
                )
                if other is None:
                    fail(f"old colored emoji not found in current: {row}")
                real = row + (JOINER, genders[1 - other], POSTFIX)
                if real not in data["colored"]:
                    fail(f"old colored emoji not found with a gender: {row}")
                for color in COLORS:
                    self.add_alias(
                        bare(real[:1] + (color,) + real[2:]),
                        bare(row[:1] + (color,) + row[2:]),
                    )
        for sent, real in FLAG_ALIASES:
            self.add_alias(bare(real), bare(sent))

    def add_one(self, bare_id, emoji_id):
        index = self.map.get(bare_id)
        if index is None:
            index = len(self.list)
            self.map[bare_id] = index
            self.list.append((emoji_id, bare_id))
            if bare_id in self.aliases:
                self.aliases_added.add(bare_id)
                for alias in self.aliases[bare_id]:
                    if alias in self.map:
                        fail(f"emoji alias already in the map: {alias}")
                    self.map[alias] = index
            if bare_id in {bare(row) for row in POSTFIX_REQUIRED}:
                self.postfix_required.add(index)
        elif self.list[index][1] != bare_id and self.map[bare_id] != index:
            fail(f"same emoji found with a different id: {bare_id}")
        return index

    def append_category(self, category):
        cells = []
        for ids in category:
            if any(code in COLORS for code in ids):
                fail("colour code found in a category emoji")
            bare_id = bare(ids)
            emoji_id = ids[:-1] if len(ids) == 2 and ids[-1] == POSTFIX else ids
            index = self.add_one(bare_id, emoji_id)
            if bare_id in self.variated:
                rest = ids[1:]
                # A few uncolored emoji have two U+FE0F, colored ones only one.
                if rest.count(POSTFIX) == 2 and rest[0] == POSTFIX:
                    rest = rest[1:]
                for color in COLORS:
                    colored = (ids[0], color) + rest
                    self.add_one(bare(colored), colored)
            elif bare_id in self.double:
                same, different = self.double[bare_id]
                for color1 in COLORS:
                    for color2 in COLORS:
                        pattern = same if color1 == color2 else different
                        colored = tuple(
                            color1 if c == COLORS[0] else color2 if c == COLORS[1] else c
                            for c in pattern
                            if c != POSTFIX
                        )
                        self.add_one(colored, colored)
            cells.append(index)
        self.categories.append(cells)


# --- output ------------------------------------------------------------------


def load_sheets(directory, count):
    from PIL import Image

    sheets = []
    for number in range(1, (count + COLUMNS * ROWS_PER_SHEET - 1) // (COLUMNS * ROWS_PER_SHEET) + 1):
        path = directory / f"emoji_{number}.webp"
        if not path.exists():
            fail(f"{path} is missing: {count} emoji need {number} sheets or more")
        sheets.append(Image.open(path).convert("RGBA"))
    if (directory / f"emoji_{len(sheets) + 1}.webp").exists():
        fail("more sheets than the emoji list fills: emoji.txt and the sheets differ")
    in_last = count - (len(sheets) - 1) * COLUMNS * ROWS_PER_SHEET
    for index, sheet in enumerate(sheets):
        rows = ROWS_PER_SHEET if index + 1 < len(sheets) else -(-in_last // COLUMNS)
        if sheet.size != (COLUMNS * CELL, rows * CELL):
            fail(
                f"emoji_{index + 1}.webp is {sheet.size}, expected "
                f"{(COLUMNS * CELL, rows * CELL)}: emoji.txt and the sheets differ"
            )
    return sheets


def cell_image(sheets, index):
    sheet, in_sheet = divmod(index, COLUMNS * ROWS_PER_SHEET)
    row, column = divmod(in_sheet, COLUMNS)
    box = (column * CELL, row * CELL, (column + 1) * CELL, (row + 1) * CELL)
    return sheets[sheet].crop(box)


def encode_cell(image, quality):
    out = io.BytesIO()
    if quality >= 100:
        image.save(out, "WEBP", lossless=True, quality=100, method=6)
    else:
        image.save(out, "WEBP", quality=quality, alpha_quality=100, method=6)
    return out.getvalue()


def write_pack(path, cells):
    header = struct.pack("<4sIII", b"SZEP", 1, CELL, len(cells))
    offset = len(header) + 4 * (len(cells) + 1)
    offsets = []
    for cell in cells:
        offsets.append(offset)
        offset += len(cell)
    offsets.append(offset)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("wb") as out:
        out.write(header)
        out.write(struct.pack(f"<{len(offsets)}I", *offsets))
        for cell in cells:
            out.write(cell)
    return offset


def rust_string(ids):
    return '"' + "".join(f"\\u{{{code:x}}}" for code in ids) + '"'


def write_table(path, builder, source):
    keys = sorted(builder.map.items(), key=lambda item: "".join(map(chr, item[0])).encode())
    lines = [
        "// Generated by build-aux/import-telegram-emoji.py, do not edit.",
        f"// Source: {source}",
        "",
        "/// Number of pictures in the pack.",
        f"pub(super) const COUNT: u16 = {len(builder.list)};",
        "",
        "/// Cells that are an emoji only when U+FE0F follows (™, ©, ®).",
        "pub(super) const POSTFIX_REQUIRED: &[u16] = &["
        + ", ".join(str(index) for index in sorted(builder.postfix_required))
        + "];",
        "",
        "/// Emoji sequence without U+FE0F -> cell, sorted by the bytes of the key.",
        "#[rustfmt::skip]",
        "pub(super) static CELLS: &[(&str, u16)] = &[",
    ]
    lines += [f"    ({rust_string(key)}, {index})," for key, index in keys]
    lines += ["];", ""]
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines), encoding="utf-8")
    return len(keys)


def write_contact_sheet(path, sheets, builder, indices):
    """Cells next to their sequence, for checking the order by eye."""
    from PIL import Image, ImageDraw

    width = 8
    rows = -(-len(indices) // width)
    sheet = Image.new("RGBA", (width * 150, rows * 100), (255, 255, 255, 255))
    draw = ImageDraw.Draw(sheet)
    for position, index in enumerate(indices):
        x, y = (position % width) * 150, (position // width) * 100
        cell = cell_image(sheets, index)
        sheet.paste(cell, (x + 4, y + 2), cell)
        text = f"#{index}\n" + " ".join(f"{c:X}" for c in builder.list[index][0])
        wrapped = "\n".join(text[i : i + 22] for i in range(0, len(text), 22))
        draw.text((x + 80, y + 2), wrapped.replace("\n\n", "\n"), fill=(0, 0, 0, 255))
    sheet.save(path)


def main():
    root = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("tdesktop", type=Path, help="a Telegram Desktop checkout")
    parser.add_argument("--emoji-txt", type=Path)
    parser.add_argument("--data-old", type=Path)
    parser.add_argument("--pack", type=Path, default=root / "data/resources/emoji/telegram-emoji.pack")
    parser.add_argument("--table", type=Path, default=root / "src/utils/telegram_emoji/table.rs")
    parser.add_argument("--quality", type=int, default=90, help="WebP quality of a cell; 100 is lossless")
    parser.add_argument("--source", default="", help="what to name as the source in the table's header")
    parser.add_argument("--contact-sheet", type=Path, help="write a picture of sample cells with their sequences")
    parser.add_argument("--sample", default="", help="cells of the contact sheet: comma separated numbers or emoji")
    parser.add_argument("--dry-run", action="store_true", help="check the inputs, write nothing")
    args = parser.parse_args()

    telegram = args.tdesktop / "Telegram"
    emoji_txt = args.emoji_txt or telegram / "lib_ui/emoji.txt"
    data_old = args.data_old or telegram / "codegen/codegen/emoji/data_old.cpp"
    for path in (emoji_txt, data_old):
        if not path.exists():
            fail(f"{path} not found (are the submodules checked out?)")

    builder = Builder(read_data(emoji_txt), read_data_old(data_old))
    count = len(builder.list)
    sheets = load_sheets(telegram / "Resources/emoji", count)
    print(f"{count} pictures in {len(sheets)} sheets, {len(builder.map)} sequences")

    if args.contact_sheet:
        indices = []
        for item in filter(None, args.sample.split(",")):
            if item.isdigit():
                indices.append(int(item))
            else:
                indices.append(builder.map[bare(input_id(item))])
        # The last cell of every sheet, where a shifted order would show.
        per_sheet = COLUMNS * ROWS_PER_SHEET
        indices += [min((n + 1) * per_sheet, count) - 1 for n in range(len(sheets))]
        write_contact_sheet(args.contact_sheet, sheets, builder, indices)
    if args.dry_run:
        return

    cells = [encode_cell(cell_image(sheets, index), args.quality) for index in range(count)]
    size = write_pack(args.pack, cells)
    keys = write_table(args.table, builder, args.source or "Telegram Desktop")
    print(f"{args.pack}: {size} bytes; {args.table}: {keys} keys")


if __name__ == "__main__":
    main()
