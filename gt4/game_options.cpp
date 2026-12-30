// GT4's own options from the in-game menu (#417): game_options.hpp has the interface.
//
// The options block is in the career, at [0x00622F4C] + 0x38CB0 (docs/game-notes.md, "The options block"). The Options screen's script writes its fields,
// calls 0x004365B8 (apply), which copies the units to the global every speed on screen is converted by, and raises the "needs a save" flag. apply()
// writes the same words. A running race follows some of them by itself and has a copy of others:
//
//   speed unit      the global 0x006244D8, read each time a speed is shown; the speedometer keeps its scale until the display's refresh byte is set, and its
//                   "mph" or "km/h" picture until its pointer is 0, which is how each kind of meter knows it has to look its pictures up (0x003A8708,
//                   0x003A78B8, 0x003A9E80, 0x003AD458). race_frame does both
//   race effects    read every frame by 0x00391ED0
//   race HUD, map,  RaceDisplay::reset 0x0039B3E8 copies the flags to the display + 92, and 0x0039CCF0 from there to the ones drawn (+ 88) in the two
//   steering gauge  driving modes; race_frame does both for the bits that changed, so what an event hides by itself stays hidden
//   race music      0x0033D568 multiplies it into a track's volume when the track starts (music + 444); race_frame puts the new value there
//   transmission    given to each car when a race is set up (0x003C0C40). Left alone: a replay keeps the pad and the gearbox the race started with, so
//                   changing it halfway would play back another race (expected, not tested)

#include "gt4/game_options.hpp"

#include "ps2/memory.hpp"
#include "ps2/system.hpp"

#include <atomic>
#include <bit>
#include <cmath>
#include <cstddef>

namespace gt4::game_options {

namespace {

constexpr std::uint32_t kCareer = 0x00622F4C, kCareerVtable = 0x00687E50, kKey = 0x13DFC, kNeedsSave = 0x3ADC0;
constexpr std::uint32_t kBlock = 0x38CB0;                                                      // in the career
constexpr std::uint32_t kUnit = 0x10, kMusic = 0x70, kEffects = 0x78, kAutomatic = 0x10C8, kHud = 0x1140;  // in the block
constexpr std::uint32_t kLiveUnit = 0x006244D8;

// The HUD flags. Screen Display is not one of them: the game's script sets the meter, time, lap, position, car name, suggested gear and G meter
// (0x8 to 0x200) and the layout (0x400) to one of two sets.
constexpr std::uint32_t kMap = 0x2, kSteering = 0x4, kLayout = 0x400, kLayoutBits = 0x7F8, kNormal = 0x3F8, kSimple = 0x458;
constexpr std::uint32_t kRawPerStep = 8, kRawFull = 128;

// The race: RaceDisplay's fields, the kind of race it belongs to, the race, its music.
constexpr std::uint32_t kKind = 4, kDisplayMode = 32, kRefresh = 49, kDrawn = 88, kDriving = 92;
// The first picture of each kind of meter: the dials, the bar of the chase camera, the Prius's
// and the one whose pictures are named mtr_*.
constexpr std::uint32_t kMeterPictures[] = {264 + 96, 3416 + 60, 14844 + 16, 15968 + 24};
constexpr std::uint32_t kRace = 0x84, kRaceMode = 0xCC8, kRaceMusic = 0xCF88, kTrackVolume = 444;
constexpr std::uint32_t kMixer = 0x00623A48, kMusicLevel = 20;

constexpr std::size_t kCount = static_cast<std::size_t>(Option::count);
// What the menu asked for: the value + 1, 0 for nothing.
std::atomic<int> g_wanted[kCount];

// What the race on screen still has to take over (emulation thread only).
struct Pending {
    std::uint32_t hud = 0;             // the flags that changed
    bool unit = false;
    std::uint64_t until = 0;           // a split screen has two displays: both draw by this frame, 0 before the first one
    bool music = false;
    std::uint32_t music_before = 0;    // the raw volume a track that is playing started with
};
Pending g_pending;

// Up to 64 KB from the end, which covers the offsets above; the mixer is allocated near the top.
bool in_ram(std::uint32_t at) { return at >= 0x100000 && at < ps2::kRamSize - 0x10000 && at % 4 == 0; }

// The options block, 0 before the game builds its career.
std::uint32_t block() {
    const std::uint32_t career = ps2::ld32(kCareer);
    return in_ram(career) && ps2::ld32(career) == kCareerVtable ? career + kBlock : 0;
}

int volume_step(std::uint32_t raw) { return static_cast<int>(raw / kRawPerStep); }  // the default 115 is 14 on the game's screen

int read(Option option, std::uint32_t at) {
    switch (option) {
    case Option::speed_unit: return ps2::ld8(at + kUnit) != 0;
    case Option::transmission: return ps2::ld32(at + kAutomatic) != 0;
    case Option::race_hud: return (ps2::ld32(at + kHud) & kLayout) != 0;
    case Option::map: return (ps2::ld32(at + kHud) & kMap) != 0;
    case Option::steering: return (ps2::ld32(at + kHud) & kSteering) != 0;
    case Option::race_music: return volume_step(ps2::ld32(at + kMusic));
    case Option::race_effects: return volume_step(ps2::ld32(at + kEffects));
    default: return 0;
    }
}

void write_hud(std::uint32_t at, std::uint32_t mask, std::uint32_t value) {
    const std::uint32_t before = ps2::ld32(at + kHud), after = (before & ~mask) | value;
    ps2::st32(at + kHud, after);
    g_pending.hud |= before ^ after;
    g_pending.until = 0;
}

void write(Option option, int value, std::uint32_t at) {
    const std::uint32_t on = value != 0;
    switch (option) {
    case Option::speed_unit:
        ps2::st8(at + kUnit, static_cast<std::uint8_t>(on));
        ps2::st32(kLiveUnit, on);
        g_pending.unit = true;
        g_pending.until = 0;
        break;
    case Option::transmission: ps2::st32(at + kAutomatic, on); break;
    case Option::race_hud: write_hud(at, kLayoutBits, on ? kSimple : kNormal); break;
    case Option::map: write_hud(at, kMap, on ? kMap : 0); break;
    case Option::steering: write_hud(at, kSteering, on ? kSteering : 0); break;
    case Option::race_music:
        if (!g_pending.music) g_pending.music_before = ps2::ld32(at + kMusic);
        g_pending.music = true;
        ps2::st32(at + kMusic, static_cast<std::uint32_t>(value) * kRawPerStep);
        break;
    case Option::race_effects: ps2::st32(at + kEffects, static_cast<std::uint32_t>(value) * kRawPerStep); break;
    default: break;
    }
}

void display_to_race(std::uint32_t display, std::uint32_t flags) {
    if (const std::uint32_t changed = g_pending.hud) {
        const std::uint32_t driving = (ps2::ld32(display + kDriving) & ~changed) | (flags & changed);
        ps2::st32(display + kDriving, driving);
        // Modes 0 and 1 are the player driving; a replay (2, 3) has flags of its own.
        if (ps2::ld32(display + kDisplayMode) < 2) ps2::st32(display + kDrawn, driving);
    }
    if (g_pending.unit)
        for (const std::uint32_t picture : kMeterPictures) ps2::st32(display + picture, 0);
    ps2::st8(display + kRefresh, 1);  // as the game does after it changes the flags (0x003A1F38)
}

// The track playing takes the new volume, when it is one the option applies to: its volume is then the mixer's music level times the option.
void music_to_race(std::uint32_t display, std::uint32_t raw) {
    const std::uint32_t kind = ps2::ld32(display + kKind), mixer = ps2::ld32(kMixer);
    if (!in_ram(kind) || !in_ram(mixer)) return;
    const std::uint32_t race = ps2::ld32(kind + kRace), music = race + kRaceMusic;
    if (!in_ram(race) || ps2::ld32(music) != kind || ps2::ld32(race + kRaceMode) >= 2) return;
    const float level = std::bit_cast<float>(ps2::ld32(mixer + kMusicLevel)) / static_cast<float>(kRawFull);
    const float now = std::bit_cast<float>(ps2::ld32(music + kTrackVolume));
    if (std::fabs(now - level * static_cast<float>(g_pending.music_before)) > 1e-3f) return;
    ps2::st32(music + kTrackVolume, std::bit_cast<std::uint32_t>(level * static_cast<float>(raw)));
}

}

bool available() {
    const std::uint32_t at = block();
    return at && ps2::ld32(at - kBlock + kKey) != 0;  // the key is drawn when a game starts and comes with its save; 0 without one
}

int get(Option option) {
    const int wanted = g_wanted[static_cast<std::size_t>(option)].load();
    if (wanted) return wanted - 1;
    const std::uint32_t at = block();
    return at ? read(option, at) : 0;
}

void set(Option option, int value) { g_wanted[static_cast<std::size_t>(option)].store(value + 1); }

void apply() {
    for (std::size_t i = 0; i < kCount; ++i) {
        int wanted = g_wanted[i].load();
        if (!wanted) continue;
        const Option option = static_cast<Option>(i);
        const int value = wanted - 1;
        // Only when it differs, so the save stays as it was while nothing changes (a new game's volume is 115, which step 14 would make 112).
        if (const std::uint32_t at = block(); at && read(option, at) != value) {
            write(option, value, at);
            ps2::st32(at - kBlock + kNeedsSave, 1);
        }
        g_wanted[i].compare_exchange_strong(wanted, 0);  // unless the menu asked for another one meanwhile
    }
}

void race_frame(std::uint32_t display) {
    if (!g_pending.hud && !g_pending.unit && !g_pending.music) [[likely]]
        return;
    const std::uint32_t at = block();
    if (!at) return;
    if (g_pending.hud || g_pending.unit) {
        const std::uint64_t frame = ps2::frame_count();
        if (!g_pending.until) g_pending.until = frame + 2;
        if (frame <= g_pending.until) display_to_race(display, ps2::ld32(at + kHud));
        else g_pending.hud = 0, g_pending.unit = false;
    }
    if (g_pending.music) {
        music_to_race(display, ps2::ld32(at + kMusic));
        g_pending.music = false;
    }
}

}
