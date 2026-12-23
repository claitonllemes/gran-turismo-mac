#pragma once

// Interface of the GS message queue (implementation in queue.cpp): the message Type, thread Role and wait Why enums, the Ring class
// (render, vu and outbox rings), post, and wait / notify with the time each thread spent waiting.

#include <atomic>
#include <condition_variable>
#include <cstddef>
#include <cstdint>
#include <memory>
#include <mutex>

namespace ps2::gs::queue {

enum Type : std::uint32_t { kWrap, kGif, kGifReset, kReset, kSoftReset, kVblank, kPresent, kDownload, kVif1, kVif1Write, kVuReset, kState, kVuFence, kDownloadAsync, kPath3Idle };

enum class Role { Emulation, Vu, Render };
// Why a thread waits, so the speed line can split the emulation thread's idle time (#48).
enum class Why { Ring, Present, VuFence, Download, State, Count };

struct Header {
    std::uint32_t type, bytes, arg0, arg1;
};

class Ring {
public:
    void start(std::size_t capacity);
    bool active() const { return capacity_ != 0; }
    // One message; its payload may come in two pieces (`rest` follows `data`), so that a packet that wraps VU memory is copied once.
    void post(Type type, std::uint32_t arg0, std::uint32_t arg1, const void *data, std::uint32_t bytes, const void *rest = nullptr, std::uint32_t rest_bytes = 0);
    bool peek(Header &header, const std::uint8_t *&payload);
    void pop(const Header &header);
    void wait_for_work(int timeout_ms);
    void wake();

private:
    std::unique_ptr<std::uint8_t[]> buffer_;
    std::uint64_t capacity_ = 0;
    alignas(64) std::atomic<std::uint64_t> head_{0};
    alignas(64) std::atomic<std::uint64_t> tail_{0};
    alignas(64) std::atomic<std::uint32_t> posted_{0};
    alignas(64) std::atomic<std::uint32_t> freed_{0};
    std::atomic<std::uint32_t> consumer_waiting_{0}, producer_waiting_{0};
    std::mutex wake_mutex_;
    std::condition_variable wake_cv_;
};

Ring &render();
Ring &vu();
Role &role();
Ring &outbox();

bool active();
bool vu_active();
void post(Type type, std::uint32_t arg0, std::uint32_t arg1, const void *data, std::uint32_t bytes, const void *rest = nullptr, std::uint32_t rest_bytes = 0);

void wait(std::atomic<std::uint32_t> &value, std::uint32_t seen, Why why);
double waited_ms(Role role);
// Time the emulation thread spent in wait() for one cause.
double emulation_waited_ms(Why why);
void notify(std::atomic<std::uint32_t> &value);

}
