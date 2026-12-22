#pragma once

// The speed line's meters (#355): the GPU's busy time as a union of intervals, and the render thread's waits on the GPU by class. Plain C++, no Metal.

#include <algorithm>
#include <atomic>
#include <cstdint>
#include <ctime>
#include <string>
#include <vector>

namespace ps2::gs::meters {

// The union of time intervals that arrive about in order: add() returns the part of [start, end] no earlier interval covered. The GS frames and the window passes run on two
// queues (#345), so a short window pass can end, and be reported, inside a long frame buffer: the recent intervals are kept apart, sorted, and merged where they touch. Only the
// newest kMax are kept; time before the oldest one dropped counts as covered, so a very late interval is undercounted, never counted twice.
class BusyIntervals {
public:
    double add(double start, double end) {
        start = std::max(start, floor_);
        if (!(end > start)) return 0.0;
        int i = 0;
        while (i < n_ && at_[i].end < start) ++i;
        Interval merged{start, end};
        double fresh = end - start;
        int j = i;
        for (; j < n_ && at_[j].start <= end; ++j) {
            fresh -= std::min(end, at_[j].end) - std::max(start, at_[j].start);
            merged = {std::min(merged.start, at_[j].start), std::max(merged.end, at_[j].end)};
        }
        if (i < j) {
            at_[i] = merged;
            std::copy(at_ + j, at_ + n_, at_ + i + 1);
            n_ -= j - i - 1;
            return std::max(fresh, 0.0);
        }
        if (n_ == kMax) {
            if (!i) return floor_ = end, fresh;  // older than all of a full list
            floor_ = at_[0].end;
            std::copy(at_ + 1, at_ + n_, at_);
            --n_, --i;
        }
        std::copy_backward(at_ + i, at_ + n_, at_ + n_ + 1);
        at_[i] = merged;
        ++n_;
        return fresh;
    }

private:
    static constexpr int kMax = 32;
    struct Interval {
        double start, end;
    };
    Interval at_[kMax] = {};
    int n_ = 0;
    double floor_ = 0.0;
};

// What the render thread waited for: a target's pages for a read of GS memory by the CPU (WriteBack), a debt of #346 (Settle), pages the EE downloads (Download), or a free slot
// among the command buffers in flight, the frames' or the presents' (Semaphore: the GPU is behind).
enum class Wait { WriteBack, Settle, Download, Semaphore };
constexpr int kWaits = 4;

// Running totals of the waits that blocked, read by the speed line from another thread. A wait that finds the GPU done takes no clock and counts nothing here.
inline std::atomic<std::uint64_t> g_wait_n[kWaits] = {}, g_wait_ns[kWaits] = {};

// PS2_HW_ETIME=1 only: every wait that blocked, to name the one behind an idle gap of the GPU. The render thread's.
struct WaitRec {
    std::uint64_t t0, t1;  // now_ns()
    std::string why;
};
inline bool g_log_waits = false;
inline std::vector<WaitRec> g_wait_log;

// mach_absolute_time in ns, the clock of Metal's GPUStartTime (steady_clock counts the machine's sleep too).
inline std::uint64_t now_ns() { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }

// The render thread was blocked from `t0` until now. Returns the ms.
inline double note_wait(Wait what, std::uint64_t t0, const char *why) {
    static constexpr const char *kNames[kWaits] = {"write-back", "settle", "download", "semaphore"};
    const std::uint64_t t1 = now_ns(), ns = t1 - t0;
    const int i = static_cast<int>(what);
    g_wait_n[i].fetch_add(1, std::memory_order_relaxed);
    g_wait_ns[i].fetch_add(ns, std::memory_order_relaxed);
    if (g_log_waits) g_wait_log.push_back({t0, t1, std::string(kNames[i]) + " (" + why + ")"});
    return static_cast<double>(ns) / 1e6;
}

}  // namespace ps2::gs::meters
