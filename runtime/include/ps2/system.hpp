#pragma once

// The machine as the runner sees it: Options, Press / AxisPress / Patch, Gameplay options, the event scheduler (now, schedule), boot / run /
// halt, save and load state, frame capture and window attach / present, the graphics, render and VU threads, and pacing stats. Defined in src/system.cpp.

#include "cpu.hpp"

#include <atomic>
#include <cstdint>
#include <functional>
#include <string>
#include <vector>

namespace ps2 {

inline constexpr std::uint64_t kEeClock = 294912000ull;
inline constexpr std::uint32_t kHandlerReturn = 0x00001000u;
inline constexpr std::uint32_t kIdle = 0x00001010u;

extern Cpu g_cpu;

struct Press {
    std::uint64_t frame;
    std::uint32_t frames;
    std::uint16_t buttons;
    std::uint8_t stick = 0;
};

struct Patch {
    std::uint8_t place;
    std::uint8_t bytes;
    std::uint32_t address;
    std::uint64_t value;
};

struct AxisPress {
    std::uint64_t frame;
    std::uint32_t frames;
    int axis;
    std::uint8_t value;
};

struct Options {
    bool trace_syscalls = false;
    bool trace_io = false;
    bool trace_threads = false;
    bool pal = true;
    bool widescreen = false;
    bool progressive = false;
    bool rate_forced = false;
    std::uint64_t max_frames = 0;
    std::string misses_path;
    std::string disc_path;
    bool trace_iop_modules = false;
    bool trace_iop_hle = false;
    std::string frames_dir;
    std::uint32_t frame_every = 60;
    std::vector<Press> presses;
    std::vector<AxisPress> axis_presses;
    std::vector<Patch> patches;
    std::function<void()> on_vblank;
    std::string memcard_path;
    std::function<void()> on_memcard_saved;
    std::string save_state_path;
    std::uint64_t save_state_frame = 0;
    // The achievements earned, which the game writes, and what the launcher's save editor changed, which it reads (#376). Empty keeps nothing.
    std::string achievements_path;
    std::string save_edits_path;
    // The speed over each Power & Speed test, which the game writes for the launcher's chart. Empty keeps nothing.
    std::string speed_tests_path;
};

extern Options g_options;

// A driving aid (#421): as the car's own settings have it, or off or on for every car.
enum class Aid : std::uint8_t { car, off, on };

// The race's dials (#422): as GT4 picks them for each view, the round ones or the digits in every view, or none.
enum class Dials : std::uint8_t { view, analog, digital, off };

// Player options that native hooks read while the game runs (epic #132). The runner's menu changes them on the window
// thread and hooks on the EE thread, so they are atomics; each is neutral by default.
struct Gameplay {
    // FoV zoom (#134, #163): the race camera's projection scales by k = 1 + fov_steps / 128, from -64 (0.5) to 128 (2.0).
    std::atomic<int> fov_steps{0};
    // 360-degree chase camera (#135): the right stick turns the chase camera and no longer works the pedals. Off by default.
    std::atomic<bool> camera_360{false};
    // The chase camera's lag behind the car (#422): 0 the game's own, 1 loose, 2 looser.
    std::atomic<int> chase_camera{0};
    // The first view without the blur and jolt of a crash (#422).
    std::atomic<bool> steady_view{false};
    // The race HUD's dials and items (#422), while driving; what GT4's own Race HUD option hides stays hidden.
    std::atomic<Dials> dials{Dials::view};
    std::atomic<bool> hud_position{true}, hud_laps{true}, hud_times{true};
    std::atomic<bool> lap_gap{false}; // the live gap to the best lap (#432)
    // Races at the screen's shape (#136): 0 keeps the game's 16:9 picture; a ratio R (16:10 to 16:9) fills a screen of that shape in
    // races, with the HUD kept at 16:9; -1 takes R from the window (Auto). Read when a race camera is set up, so a change applies from
    // the next race.
    std::atomic<float> race_aspect{0.0f};
    // Wind (#164): the percent of the game's two wind volumes for the player's car, 100 (the game's own), 50 or 0.
    std::atomic<int> wind_volume{100};
    // Every course in Arcade (#231): the course-available check answers yes for Arcade's lists, without writing the save.
    // Read when a course list is built, so a change applies the next time one opens. Off by default.
    std::atomic<bool> arcade_courses{false};
    // Skip the intro (#277): the boot script reads the save's opening_after_autoload option as off, so a boot that loads a
    // save goes to where it resumes without the logo, the opening movie and the title screen. Read once at boot, so a change applies from the next start. Off by default.
    std::atomic<bool> skip_intro{false};
    // Real car data (#419): a few cars take the published weight or weight distribution of the real car, except in license tests, missions and replays
    // from a memory card. Set once at boot, so a race and its replay have the same cars; a change applies from the next start. Off by default.
    std::atomic<bool> car_data{false};
    // Race length (#420): the laps of GT Mode's races times 1 to 10, with the prizes in proportion; a fifth of the laps in 1,000 Miles! and Formula GT; up to
    // 99 laps in Arcade. Set once at boot, so a championship has the same length from its first race to its last. Neutral by default.
    std::atomic<int> race_laps{1};
    std::atomic<bool> short_series{false}, arcade_laps{false};
    // Tells the player, when an event is opened, that the car needs an oil change or is worn (#431). Off by default.
    std::atomic<bool> care_notice{false};
    // Event rules (#423): the classic events take cars up to 1979 instead of 1970; a single race already won takes any car. Set once at boot, off by default.
    std::atomic<bool> classics_1979{false}, won_any_car{false};
    // Garage button on the page with an event's rules (#426). Set once at boot, off by default.
    std::atomic<bool> event_garage{false};
    // A mark on the cars already owned, in the used car lots and the dealers (#436). Set once at boot, off by default.
    std::atomic<bool> owned_cars{false};
    // Driving aids (#421): stability control (ASM) and traction control (TCS) in GT Mode's races. Read when a race starts, so a change applies from the next one.
    std::atomic<Aid> asm_oversteer{Aid::car}, asm_understeer{Aid::car}, tcs{Aid::car};
};

extern Gameplay g_gameplay;

// A race shows (#168): the game's race HUD hook (gt4/aspect.cpp, RaceDisplay::render) calls note_race every frame it draws,
// on the EE thread; race_shows answers on any thread whether that happened in the last 30 frames. The runner makes the
// controller's triggers pedals only while it is true, and R2/L2 elsewhere.
void note_race();
bool race_shows();

struct ThreadContext {
    Reg128 r[32];
    Reg128 hi, lo;
    std::uint32_t sa, pc;
    std::uint32_t f[32];
    std::uint32_t facc, fcr31;
};

void save_context(const Cpu &c, ThreadContext &t);
void load_context(Cpu &c, const ThreadContext &t);

std::uint64_t now();
std::uint64_t hblank_cycles();
void set_budget(Cpu &c, std::int64_t cycles);
void schedule(int event, std::uint64_t at, std::function<void()> action);
std::uint64_t scheduled_at(int event);
bool preempt(Cpu &c);

bool has_code(std::uint32_t pc);
void raise_intc(unsigned cause);
void request_reschedule();
void request_iop_sync();
void sync_iop();

bool load_elf(const std::string &path, std::uint32_t &entry);
void boot(std::uint32_t entry, const std::vector<std::string> &args);
int run();
void halt(const std::string &reason);
bool save_state(const std::string &path);
bool load_state(const std::string &path);
bool load_state(const std::uint8_t *data, std::size_t size);
bool halted();
const std::string &halt_reason();
std::uint64_t frame_count();
// Sets the frame number frame_count() returns, for tools that drive the GS without the game (gs-replay).
void set_frame_count(std::uint64_t frame);

bool display_frame(std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height);

// A CAMetalLayer and its size in pixels.
struct WindowTarget {
    void *layer = nullptr;
    std::uint32_t width = 0, height = 0;
};

// Lets the hardware renderer present straight to the window instead of handing frames back.
bool attach_window(const WindowTarget &target);
void resize_window(std::uint32_t width, std::uint32_t height);
bool present_frame();
// A picture drawn over the game inside the picture area (straight RGBA bytes, any size up to 1280x720); null clears it. Any thread.
void set_overlay(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height);
// #225: whether the renderer's pipelines are cached on disk (false: the first start compiles them for minutes), and the renderer's start itself, which blocks until
// they are built. Call it from a thread of its own after attach_window so the window stays alive; any other order leaves it to the first primitive.
bool graphics_cached();
void start_graphics();
void init_graphics();
void start_render_thread();
void start_vu_thread();
void run_vu_thread();
double vu_thread_idle_ms();
double thread_waited_ms(int role);
// The emulation thread's waits split by cause, and its GS->host downloads (misses waited, hits came from the cache), with the synchronous GPU readbacks the GS
// thread made for downloads and state saves (#84). Running totals.
struct EmulationWaits {
    double ring_ms = 0, present_ms = 0, vu_fence_ms = 0, download_ms = 0, state_ms = 0;
    std::uint64_t download_misses = 0, download_hits = 0, readbacks = 0;
};
EmulationWaits emulation_waits();
std::uint64_t vu1_interpreted_calls();
void post_present();
enum class Rendered { idle, presented, busy };
Rendered render_pending(bool surface, const std::function<void(const std::uint32_t *rgba, std::uint32_t width, std::uint32_t height)> &copy,
                        const std::function<void()> &before_present, double budget_ms);
void wait_render_work(int timeout_ms);
void wake_render_thread();
// The GPU part of the exit report, on the render thread after the emulation thread ended (#315).
void exit_report();
bool copy_frame(std::vector<std::uint32_t> &rgba, std::uint32_t &width, std::uint32_t &height);
bool parse_press(const std::string &spec, Press &press);
bool parse_axis(const std::string &spec, AxisPress &press);
bool load_patches(const std::string &path);
double gpu_busy_ms();
// How the window was fed by the display link (#61), running totals: `histogram[n]` counts the frames presented n ms after the previous one (the last
// bucket is 63 ms and over), `repeats` display ticks with no new picture, `dropped` pictures replaced before a tick showed them, `skipped` ticks
// with no window pass free, `system_dropped` drawables the system never showed. Zero without the hardware renderer.
struct PresentPacing {
    std::uint64_t ticks = 0, repeats = 0, dropped = 0, skipped = 0, system_dropped = 0;
    std::uint32_t histogram[64] = {};
};
PresentPacing present_pacing();
// The display link as a clock for the game (#61): ticks so far, their rate in Hz (0 while the window gets none) and a wait for a tick after the given count.
struct DisplayClock {
    std::uint64_t ticks = 0;
    double hz = 0.0;
};
DisplayClock display_clock();
bool wait_display_tick(std::uint64_t after, int timeout_ms);
// PS2_HW_WAITS=1 only (`on` is false otherwise): running totals in ms of where the render thread's time goes (gs.hpp `RenderProfile`).
struct RenderProfile {
    bool on = false;
    double gif = 0, vblank = 0, present = 0, download = 0, before = 0, after = 0, transfer = 0, clut = 0;
    // Always on, hardware renderer only (#339): see gs::RenderProfile.
    std::uint64_t cb_n = 0;
    double cb_queue = 0, cb_sched = 0, cb_run = 0, cb_callback = 0, cb_queue_max = 0, cb_callback_max = 0, alloc_mb = 0;
    std::uint32_t targets = 0, textures = 0;  // `textures`, `texture_mb`: the texture cache (#366)
    double texture_mb = 0;
    // Always on (#355): see gs::RenderProfile.
    double gpu_gs = 0, gpu_window = 0, wait_ms[4] = {};
    std::uint64_t wait_n[4] = {};
    double long_msg_ms = 0;
    const char *long_msg = "";
};
RenderProfile render_profile();
std::uint64_t frames_run();
std::uint64_t primitives_drawn();
// pad 0 is the first controller port, pad 1 the second, which starts unplugged
void set_pad_buttons(std::uint16_t pressed, int pad = 0);
// The buttons last set with set_pad_buttons or by --press (set bit = held), from any thread: native hooks read the
// player's pad here instead of the game's RAM (#134).
std::uint16_t pad_buttons(int pad = 0);
void set_pad_axis(int axis, std::uint8_t value, int pad = 0);
// A stick's tilt from -1 to 1 as the host reads it, before it becomes the byte GT4 sees (#149), from any thread: native
// hooks that want the stick in proportion read it here (#135). Axes as set_pad_axis: 0 rx, 1 ry, 2 lx, 3 ly.
void set_pad_tilt(int axis, float tilt, int pad = 0);
float pad_tilt(int axis, int pad = 0);
void set_pad_pressure(int button, std::uint8_t value, int pad = 0);
// Controller input recording (#146), before run(). record_input writes the first port's pad as the game reads it, one
// line per vblank, holding the host's writes until each vblank; play_input feeds a recording back by frame number and
// ignores the host's controller until the recording ends. False if the file cannot be opened or read.
bool record_input(const std::string &path);
bool play_input(const std::string &path);
void set_pad_connected(int pad, bool connected);
std::uint16_t pad_rumble(int pad = 0);
void set_audio_sink(std::function<void(const std::int16_t *samples, std::size_t frames)> sink);

}
