#include "gt4/achievements/disc_tables.hpp"

#include "ps2/memory.hpp"

namespace gt4::achievements {

namespace {

constexpr std::uint32_t kGtid = 0x44495447, kGtdb = 0x42445447; // "GTID", "GTDB"

bool in_ram(std::uint64_t at, std::uint64_t size) { return at >= 0x100000 && at + size <= ps2::kRamSize; }

// The table's file in memory, checked by its first word; 0 when it is not there.
std::uint32_t file(std::uint32_t list, std::uint32_t table, std::uint32_t magic) {
    const std::uint32_t object = ps2::ld32(kDatabase + list + 4 * table);
    if (!in_ram(object, 4)) return 0;
    const std::uint32_t at = ps2::ld32(object);
    return in_ram(at, 16) && ps2::ld32(at) == magic ? at : 0;
}

// The rows' file: `{u32 id, u32 offset}[rows]` by id, a dictionary of codes, some plain rows, then each row packed as codes.
struct Rows {
    std::uint32_t at, rows = 0, row_size = 0, dictionary = 0, plain = 0, stream = 0;

    explicit Rows(std::uint32_t table) : at(file(0x134, table, kGtdb)) {
        if (at && !layout()) at = 0;
    }

private:
    bool layout() {
        rows = ps2::ld32(at + 8);
        row_size = ps2::ld32(at + 12);
        dictionary = at + 0x10 + 8 * rows;
        if (rows > 0x10000 || row_size == 0 || row_size > 0x1000 || !in_ram(dictionary, 8)) return false;
        plain = dictionary + ps2::ld32(dictionary);
        if (!in_ram(plain, 8)) return false;
        stream = plain + ps2::ld32(plain);
        return in_ram(stream, 1);
    }
};

// Reads codes from the low bit of each byte: up to 8 bits through the table of 256, longer ones through the list after it.
struct Codes {
    std::uint32_t prefix, more, count;
    std::uint64_t bit;

    std::uint32_t peek(unsigned n) const {
        std::uint32_t v = 0;
        for (unsigned i = 0; i < 4; ++i) v |= std::uint32_t{ps2::ld8(static_cast<std::uint32_t>(bit >> 3) + i)} << (8 * i);
        return (v >> (bit & 7)) & ((1u << n) - 1);
    }
    bool next(std::uint8_t &out) {
        if (!in_ram(bit >> 3, 4)) return false;
        const std::uint32_t entry = prefix + 2 * peek(8);
        if (const std::uint8_t bits = ps2::ld8(entry + 1)) return bit += bits, out = ps2::ld8(entry), true;
        const std::uint32_t v = peek(24);
        for (std::uint32_t i = 0; i < count; ++i) {
            const std::uint8_t bits = ps2::ld8(more + 8 * i);
            if (bits > 8 && bits <= 24 && (v & ((1u << bits) - 1)) == ps2::ld32(more + 8 * i + 4)) return bit += bits, out = ps2::ld8(more + 8 * i + 1), true;
        }
        return false;
    }
};

}

std::unordered_map<std::string, std::uint32_t> table_labels(std::uint32_t table) {
    std::unordered_map<std::string, std::uint32_t> out;
    const std::uint32_t at = file(0x88, table, kGtid);
    if (!at) return out;
    const std::uint32_t count = ps2::ld32(at + 4), text = at + 0x10 + 8 * count;
    if (count > 0x10000 || !in_ram(text, 0)) return out;
    out.reserve(count);
    for (std::uint32_t i = 0; i < count; ++i) {
        const std::uint32_t label = text + ps2::ld32(at + 0x10 + 8 * i);
        if (!in_ram(label, 2) || !in_ram(label + 2, ps2::ld16(label))) return {};
        std::string name;
        for (std::uint32_t k = 0, size = ps2::ld16(label); k < size; ++k) {
            const char ch = static_cast<char>(ps2::ld8(label + 2 + k));
            if (!ch) break;
            name += ch;
        }
        out.emplace(std::move(name), ps2::ld32(at + 0x14 + 8 * i));
    }
    return out;
}

std::vector<std::uint32_t> table_ids(std::uint32_t table) {
    const Rows t(table);
    std::vector<std::uint32_t> out(t.at ? t.rows : 0);
    for (std::uint32_t i = 0; i < out.size(); ++i) out[i] = ps2::ld32(t.at + 0x10 + 8 * i);
    return out;
}

std::vector<std::uint8_t> table_row(std::uint32_t table, std::uint32_t index) {
    const Rows t(table);
    if (!t.at || index >= t.rows) return {};
    // A row starts with one byte left alone, then its codes.
    Codes codes{t.dictionary + 8, t.dictionary + 8 + 512, ps2::ld32(t.dictionary + 4), (std::uint64_t{t.stream} + ps2::ld32(t.at + 0x14 + 8 * index) + 1) * 8};
    std::uint8_t head;
    if (!codes.next(head)) return {};
    std::vector<std::uint8_t> row(t.row_size);
    const unsigned how = head >> 6, base = head & 63; // 0 a plain row, 1 all of it packed, 2 a plain row with some bytes changed
    if (how == 3 || (how != 1 && base >= ps2::ld32(t.plain + 4))) return {};
    if (how != 1)
        for (std::uint32_t i = 0; i < t.row_size; ++i) row[i] = ps2::ld8(t.plain + 8 + base * t.row_size + i);
    if (how == 1) {
        for (std::uint8_t &byte : row)
            if (!codes.next(byte)) return {};
    } else if (how == 2) {
        std::vector<std::uint8_t> mask((t.row_size + 7) / 8);
        for (std::uint8_t &byte : mask)
            if (!codes.next(byte)) return {};
        for (std::uint32_t i = 0; i < t.row_size; ++i)
            if ((mask[i / 8] >> (i & 7) & 1) && !codes.next(row[i])) return {};
    }
    return row;
}

}
