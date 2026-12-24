#pragma once

// The disc's car database as the running game keeps it in its memory (#390): the labels and the rows of the RACE and GENERIC_CAR tables, which turn the
// catalogue's labels into places in the save. The game loads them at boot and keeps them for good, also in a race. The database object is at 0x006235A8;
// a table's label list hangs from + 0x88 + 4 x table and its rows from + 0x134 + 4 x table, each through a pointer to the file as it is on the disc.
//
// The `GTID` and `GTDB` layouts follow GT4 Revisited's docs/FORMATS.md and docs/formats/database.md (MIT), as in launcher/src/memcard/gt4/disc.rs.

#include <cstdint>
#include <string>
#include <unordered_map>
#include <vector>

namespace gt4::achievements {

inline constexpr std::uint32_t kDatabase = 0x006235A8;
inline constexpr std::uint32_t kGenericCar = 0x00, kRace = 0x23; // table numbers

// Every label of a table and its row's id; empty when the table is not in memory.
std::unordered_map<std::string, std::uint32_t> table_labels(std::uint32_t table);

// The ids of a table's rows, in the table's order; empty when it is not in memory.
std::vector<std::uint32_t> table_ids(std::uint32_t table);

// One row, unpacked; empty when it cannot be read.
std::vector<std::uint8_t> table_row(std::uint32_t table, std::uint32_t index);

}
