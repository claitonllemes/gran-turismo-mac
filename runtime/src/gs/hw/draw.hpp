#pragma once

// Public interface of the hardware renderer's drawing (hwdraw): Options, start / before / after for each primitive, vblank, flush,
// transfer and the page-target query. Implemented by the draw_*.mm files; what they share between themselves is in draw_state.hpp.

#include "../gs.hpp"

#include <cstdint>
#include <string>

#ifdef __OBJC__
#import <Metal/Metal.h>
#endif

// Draws on Metal render pipelines (#69 untextured, #70 textured; sub-issues of #58, epic #63).
//
// Targets: a colour target (RGBA8, the same bytes for every GS frame format; CT16 holds the 5-bit values
// expanded, as the CPU renderer reads them) and a Z target (Depth32Float, or R32Uint for Z32) per
// (base, width, format) of the GS, private and without ShaderWrite, at a scale per axis. Vertices are the
// GS's own fixed-point values in the shared ring; the vertex shader converts them with the GS pixel-center
// rule and expands sprites, lines and points to quads. Pipelines come from the GS state: function
// constants for the discrete state, a uniform buffer for the values.
//
// Blend and masks (#71): the GS equation (A - B) * C + D is the pipeline's blend (dual-source: the fragment returns the colour and C = As or FIX over 128) when it is exact
// there: each of Cs and Cd gets a coefficient 0, 1, C, 1 - C or -C, C <= 1 (FIX, or As bounded from the vertex alphas and the texture's largest alpha), COLCLAMP on, no PABE,
// not CT16. A frame mask of whole channels (and RGB_ONLY) is the colour write mask. Framebuffer fetch is left for C = Ad, DATE, bits of a channel in FBMSK, CT16 (5-bit
// packing in the shader), wrap, PABE, the equations with 1 + C (Cs + (Cs - Cd) * C) and As above 0x80.
//
// Pipelines (#72): one MSL source, two ways to use it. The ubershader reads the discrete GS state from the `Draw` uniforms (every function constant is given a dummy value and
// `kUber` selects the uniforms) and always uses framebuffer fetch, so it draws any key at once; there are three, by depth attachment (none, Depth32Float, the integer Z texture of Z32),
// made before the first draw and kept in the binary archive. The first time a key is seen its specialised pipeline (function constants, fixed-function blend) is built on a worker
// thread, and the key draws with the ubershader until the pipeline is ready; the drawing thread never compiles. The archive (Caches/GT4/hw-draw-<source hash>.archive) makes the
// next run's builds a lookup. When the key's pipeline blends in fixed function the ubershader rounds the blend the way that hardware blend does, so the swap changes nothing visible.
// `Options::pipelines` picks async (default), uber, sync (the old stall, as a baseline) or compare (every checked draw run with both, bit for bit); `keys_out` lists the keys seen.
//
// Textures in pages GS memory has (uploads) are decoded on the CPU the way the CPU renderer's fetch() reads them (formats CT32/24/16,
// T8, T4 and the H variants, CLUT, TEXA and AEM applied) into RGBA8 textures, private and filled by a blit so
// the GPU keeps them compressed, cached by TEX0, TEXA, the CLUT and the version of the pages they cover (below).
// Textures in pages a target owns (#81) are read there by the shader: in place when the texture has the target's layout, else through GS addresses (the texture's swizzle, the
// target's inverse swizzle) with the format's conversion (32 to 16 bits, the bytes and nibbles of the indexed formats, TEXA) and the palette, from up to two targets. A draw
// that reads the target it draws into reads a copy of the region, made before its pass. A CLUT loaded from pages a target owns (#82) keeps its entries' GS addresses there and
// the shader reads them; they are copied into a snapshot only when that target is about to be drawn over. Pages a draw needs that another target owns are converted from it on
// the GPU. A CT24 target keeps GS memory's byte above each pixel as its alpha (the GS reads it as 0x80), for 32-bit and indexed views of it.
//
// Target table (#80): every target knows the GS pages it covers and which of them it holds (`valid`); each page has an
// owner, the target a GPU draw last wrote it in, or GS memory, and a write serial. A GPU draw takes its pages from
// every other target; a host upload, a local copy or a draw left to the CPU renderer gives them back to GS memory and
// invalidates them in every target; before a draw, the pages it touches that its target does not hold are loaded from
// GS memory at the scale. A texture's pages are versioned by their serials (no per-draw hash): a content hash is taken
// only when GS memory wrote them, and pages a target owns are versioned by serial. Targets whose pages all went
// elsewhere, or that own nothing and were not drawn for a while, are dropped at vblank. The fragment
// shader does the GS's sampling (point and bilinear, the four CLAMP modes, region clamp and repeat), TFX and TCC.
// Mipmaps (TEX1.MXL > 0, #73): the texture has its levels (each decoded from MIPTBP1/2) and the shader picks the level from Q at the PS2 pixel, as the CPU renderer does.
// The viewport reaches 1024 GS pixels past the target on every side, so that a triangle half off the
// screen is not clipped by the rasteriser, which would rebuild its edges and Z in float on the cut.
//
// Frame recording (#86): draws are recorded into one command buffer per frame (consecutive draws into the same attachments share a render pass) and committed at vblank, never waited for; a
// checked draw (gs-replay at 1x) still waits, since it is read back.
//
// `gs-replay --renderer hw` checks it draw by draw: the CPU renderer replays the capture as usual, and
// before each primitive the rectangle it touches is copied from GS memory into the Metal
// targets, drawn, read back and compared with what the CPU renderer wrote. At 1x that is exact work;
// other scales only run (no error from the API, GPU time).
namespace ps2::gs::hwdraw {

extern bool g_on;

struct Options {
    double scale_x = 1.0, scale_y = 1.0;
    // One line per draw (index, frame, primitive, rectangle, differences); empty for none.
    std::string out;
    // How a draw gets its pipeline (#72). A key's specialised pipeline (function constants) is built the first time the key is seen:
    //   Async    on a worker thread; until it is ready the key draws with the ubershader (GS state as uniforms), which exists before the first draw. The default.
    //   Uber     the ubershader only, no specialisation.
    //   Sync     the specialised pipeline is built on the drawing thread and waited for (the stall Async avoids; the baseline).
    //   Compare  every checked draw runs twice from the same input, ubershader then specialised pipeline, and the two results are compared bit for bit.
    enum class Pipelines { Async, Uber, Sync, Compare } pipelines = Pipelines::Async;
    // The keys of the drawn primitives with their draw counts and build times, written at the end (the list the precompile of #62 starts from); empty for none.
    std::string keys_out;
    // Checks the target table against the reference (#80): GS memory page by page at every event, the targets against GS memory before each 1x draw, every texture cache hit
    // against a fresh decode. Slow (a 4 MiB compare per primitive).
    bool check_targets = false;
    // gs-replay checks every 1x draw against the CPU renderer (the rectangle staged from GS memory, the result read back). A game run (#87) does not: false draws at 1x
    // the way other scales do, from the target table alone.
    bool check = true;
    // A game run (#97): the CPU rasteriser does not draw what the Metal path drew, so GS memory holds a target's pages only after a write-back (Z24 pages read as textures or
    // palettes, local copies, the pages a draw left to the CPU renderer reads, the rest of a page a transfer writes part of). gs-replay keeps it false (the CPU renderer is the reference) except with --hw-game (#117).
    bool cpu_off = false;
    // A game run (#62): the specialised keys it asks for are recorded in Caches/GT4/hw-keys-v<layout>.txt (by save_archive), and the keys recorded by earlier runs are built
    // at start on worker threads (PS2_HW_NO_PREBUILD=1 skips that). gs-replay keeps it false: its selftest's random states are no game's, and its timings stay its own.
    bool keys = false;
};

// True when the CPU rasteriser does not draw the primitives the Metal path drew (Options::cpu_off).
bool cpu_left_out();
// cpu_left_out() without the per-draw check: after() has nothing to do.
bool unchecked_game();

// The scale of the targets (1 before start()).
void scale(double &x, double &y);
// True while the targets are at the field mode's vertical scale (#126): above 1x, while the PCRTC shows interlaced fields (SMODE2 INT and FFMD), the targets are drawn at up
// to twice the vertical scale asked for (within 12.5 target pixels per GS pixel and 8 rows per GS row, never below it), so a 224-row field has up to as many target rows as
// a progressive frame and is read out without line doubling or a weave (metal.mm). vblank() switches the scale when the mode changes. PS2_NO_FIELD_SCALE=1 keeps the scale
// asked for in both modes; PS2_HW_FIELD_LOG=1 prints each switch.
bool field_rows();

#ifdef __OBJC__
// The colour target that holds page `page`'s newest contents (#80's owner), for presenting from the targets (#87). False when GS memory has them or a Z target owns the page.
struct PageTarget {
    id<MTLTexture> tex = nil;
    std::uint32_t bp = 0, bw = 0, psm = 0, w1 = 0, h1 = 0;  // base block, width in 64-pixel units, format, size in GS pixels
    bool bottom = false;  // its last draw was offset as the bottom field (XYOFFSET's OFY half a row or more past the whole row, #126)
    std::uint64_t written = 0;  // the frame command buffer that last wrote `tex` (wait_written), 0 for one long complete
};
bool page_target(std::uint32_t page, PageTarget &out);
// Before a pass of `cb`, a command buffer of another queue, reads a PageTarget's texture (#371): `cb` waits on the GPU for frame command buffer `written`, committed first when
// it is still open. Nothing is encoded when that one is complete (false). No encoder of `cb` may be open.
bool wait_written(id<MTLCommandBuffer> cb, std::uint64_t written);
// The other direction (#372): `cb` has recorded its passes that read `tex` (PageTarget textures, `n` of them, repeats allowed), and no encoder of it is open. The first pass of
// a frame command buffer that writes one of them waits for those reads on the GPU, only while `cb` is not complete. On the drawing thread; `cb` is committed before any draw
// is recorded, so waits only ever point at work committed earlier.
void note_read(id<MTLCommandBuffer> cb, const id<MTLTexture> __strong *tex, std::size_t n);
std::uint64_t read_waits();  // the waits note_read led to
#endif

// After hwmetal::init(). False means the device or the MSL did not come up.
bool start(const Options &o);
// Before the CPU renderer draws the primitive: draws it with Metal and returns true when it did
// (a textured one whose texture is a page it draws into returns false, counted as such).
bool before(const State &s, const Vertex *v, int count);
// After the CPU renderer drew it: reads the Metal targets back and compares.
void after();
// `regs`: the display registers at this vblank. Interlaced fields (SMODE2 INT and FFMD) set the vertical scale above (#126); the frame buffers DISPFB reads out are the
// display buffers PS2_HW_COLOR32 keeps at 8 bits per channel (#145).
void vblank(std::uint64_t frame, const DisplayRegs &regs);
// The display mode now (#126), outside a vblank: a state load sets the scale its mode needs before the first frame is drawn.
void display_mode(bool field);
// Commits the draws recorded so far (#86); the presenter calls it before it reads the targets. Nothing waits for them.
void flush();
// TRXDIR was written (#80): a host upload or a local copy is about to write GS memory over its destination, a download to read its source.
void transfer(const State &s, std::uint64_t dir);
// The last pixel of a host upload reached GS memory: the pages a target took from the upload (#314) load it now.
void upload_done();
// GS memory was replaced as a whole (a state load, a reset): every page is GS memory's and no target holds any.
void memory_loaded();
// Pages back into GS memory (#84, #88). A download of pages a target owns reads them back from the target at the scale, one GS pixel per target pixel at its centre, before GS
// memory is read (in transfer()); the owner keeps them, and they are not read back again until a draw writes them. save_memory does it for every owned page before a state save,
// so a state holds GS memory at 1x only, the same as the CPU and compute renderers write it: it loads at any scale and in any renderer, and a state from them loads here
// (memory_loaded, pages reloaded at the scale as draws touch them). compare_memory (gs-replay --hw-states) compares the owned pages with GS memory and writes nothing.
void save_memory();
void compare_memory();
// Downloads in a game run (#105). TRXDIR 1 only notes the pages a target owns; the write-back is done by download_now, right before GS memory is read for the download, or put
// off by download_defer: the pages are copied on the GPU at that point of the stream (committed, not waited for), and download_resolve_begin / _end put that copy into GS memory
// and take it out again around a later read of the same transfer (gs.cpp: the refresh of the EE's download cache, finished at the next vblank). Neither changes the targets.
void download_now();
bool download_defer();
// False while the GPU has not finished the copy: resolving it now would wait for the whole frame.
bool download_ready();
// The download noted at TRXDIR is not wanted: nothing is copied or written back.
void download_skip();
void download_resolve_begin();
void download_resolve_end();
// The synchronous readbacks so far (downloads and state saves), for the speed line.
std::uint64_t readbacks();
// A CLUT load (CLD) that gs.cpp decided to do (#82): entries from pages a target owns are read there by the shader, the others are GS memory's values. True in a game run (#363):
// nothing reads State::clut on the way, so gs.cpp leaves it as it is, and clut_copy() fills it with what the loads read, for the CPU rasteriser and a state save.
bool clut_load(std::uint64_t tex0, std::uint64_t texclut);
void clut_copy();
// A seeded random walk over the GS state space (no capture): each primitive is drawn and checked as in a replay.
int selftest(unsigned count, std::uint32_t seed, const Options &o);
// The report; the exit code is 0 when every draw is within the tolerance or has a listed cause.
int finish();
// A run's end: no pipeline build starts after it, the builds in flight are waited for, then the pipelines' binary archive is written when pipelines were added since
// the last write, and the recorded keys (Options::keys) when keys were added (Metal cannot write the archive while a pipeline that lists it compiles, #144). Called by
// finish() and when a game run ends; the archive is also written after the ubershaders are built. The archive is what spares the next launch the compile, whatever
// the process's Metal shader cache holds (#120).
void save_archive();
// Whether the pipelines' binary archive for this build of the shaders is on disk (#225). Without it the first start compiles every ubershader, which takes minutes.
// True with PS2_HW_NO_ARCHIVE=1 (nothing is kept then, so nothing to warn about). Callable before start().
bool pipelines_cached();
// Waits for the keys recorded by earlier runs to be built (Options::keys) and reports them. prep's shader warm-up does it (PS2_HW_PREBUILD_WAIT=1)
// before the archive is written for the last time, so the player's first race finds every recorded pipeline in it.
void wait_prebuild();
// A game run's exit line (#127): how many draws the specialised pipelines and the ubershader drew (a pipeline not ready yet, as on a cold archive). gs-replay prints it in finish().
void pipeline_report();
// PS2_HW_WAITS=1: the drawing thread's waits on the GPU by reason (#99), printed at exit by a game run.
void waits_report();

// Where the frame command buffers' time goes (#339), always on: running totals over every completed buffer in ms (`n` buffers), the maxima since the last call, and the
// state that could pile up over a session: targets alive and the device's allocated memory.
struct CbTotals {
    std::uint64_t n = 0;
    double queue_ms = 0, sched_ms = 0, run_ms = 0, callback_ms = 0, queue_max_ms = 0, callback_max_ms = 0;
    std::uint32_t targets = 0, textures = 0;  // `textures`, `texture_mb`: the texture cache (#366)
    double alloc_mb = 0, texture_mb = 0;
};
CbTotals cb_totals();

}
