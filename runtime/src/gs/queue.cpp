// Implementation of the GS message queue (interface in queue.hpp): the single-producer ring that carries GIF data and control
// messages from the emulation and VU threads to the render thread, thread roles, and the wait / notify timers behind the speed line.

#include "queue.hpp"

#include <algorithm>
#include <chrono>
#include <climits>
#include <cmath>
#include <cstring>
#include <thread>

namespace ps2::gs::queue {

namespace {

constexpr std::uint64_t align16(std::uint64_t n) { return (n + 15) & ~15ull; }

Ring g_render, g_vu;
thread_local Role g_role = Role::Emulation;
std::atomic<std::uint64_t> g_waited_us[3] = {};
std::atomic<std::uint64_t> g_emulation_waited_us[static_cast<int>(Why::Count)] = {};

struct WaitTimer {
    Why why = Why::Count;
    std::chrono::steady_clock::time_point start = std::chrono::steady_clock::now();
    ~WaitTimer() {
        const auto us = static_cast<std::uint64_t>(std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now() - start).count());
        g_waited_us[static_cast<int>(g_role)].fetch_add(us, std::memory_order_relaxed);
        if (g_role == Role::Emulation && why != Why::Count) g_emulation_waited_us[static_cast<int>(why)].fetch_add(us, std::memory_order_relaxed);
    }
};

}

double waited_ms(Role role) { return static_cast<double>(g_waited_us[static_cast<int>(role)].load(std::memory_order_relaxed)) / 1000.0; }

double emulation_waited_ms(Why why) { return static_cast<double>(g_emulation_waited_us[static_cast<int>(why)].load(std::memory_order_relaxed)) / 1000.0; }

void wait(std::atomic<std::uint32_t> &value, std::uint32_t seen, Why why) {
    const WaitTimer timer{why};
    value.wait(seen);
}

void notify(std::atomic<std::uint32_t> &value) { value.notify_all(); }

Ring &render() { return g_render; }
Ring &vu() { return g_vu; }
Role &role() { return g_role; }

Ring &outbox() {
    if (g_role == Role::Emulation && g_vu.active()) return g_vu;
    return g_render;
}

bool active() { return g_render.active(); }
bool vu_active() { return g_vu.active(); }

void post(Type type, std::uint32_t arg0, std::uint32_t arg1, const void *data, std::uint32_t bytes, const void *rest, std::uint32_t rest_bytes) {
    outbox().post(type, arg0, arg1, data, bytes, rest, rest_bytes);
}

void Ring::start(std::size_t capacity) {
    buffer_ = std::make_unique<std::uint8_t[]>(capacity);
    capacity_ = capacity;
}

void Ring::post(Type type, std::uint32_t arg0, std::uint32_t arg1, const void *data, std::uint32_t bytes, const void *rest, std::uint32_t rest_bytes) {
    const std::uint64_t need = sizeof(Header) + align16(bytes + rest_bytes);
    std::uint64_t head = head_.load(std::memory_order_relaxed);
    for (;;) {
        const std::uint64_t pos = head % capacity_;
        const std::uint64_t pad = pos + need > capacity_ ? capacity_ - pos : 0;
        const std::uint32_t seen = freed_.load(std::memory_order_acquire);
        if (head + pad + need - tail_.load(std::memory_order_acquire) <= capacity_) {
            if (pad) {
                const Header wrap{kWrap, 0, 0, 0};
                std::memcpy(buffer_.get() + pos, &wrap, sizeof wrap);
                head += pad;
            }
            break;
        }
        producer_waiting_.store(1);
        if (head + pad + need - tail_.load() > capacity_) wait(freed_, seen, Why::Ring);
    }
    std::uint8_t *at = buffer_.get() + head % capacity_;
    const Header h{type, bytes + rest_bytes, arg0, arg1};
    std::memcpy(at, &h, sizeof h);
    if (bytes) std::memcpy(at + sizeof h, data, bytes);
    if (rest_bytes) std::memcpy(at + sizeof h + bytes, rest, rest_bytes);
    head_.store(head + need, std::memory_order_release);
    wake();
}

bool Ring::peek(Header &header, const std::uint8_t *&payload) {
    std::uint64_t tail = tail_.load(std::memory_order_relaxed);
    const std::uint64_t head = head_.load(std::memory_order_acquire);
    while (tail != head) {
        const std::uint64_t pos = tail % capacity_;
        std::memcpy(&header, buffer_.get() + pos, sizeof header);
        if (header.type != kWrap) {
            payload = buffer_.get() + pos + sizeof header;
            return true;
        }
        tail += capacity_ - pos;
        tail_.store(tail, std::memory_order_release);
    }
    return false;
}

void Ring::pop(const Header &header) {
    tail_.store(tail_.load(std::memory_order_relaxed) + sizeof(Header) + align16(header.bytes), std::memory_order_release);
    freed_.fetch_add(1);
    if (producer_waiting_.exchange(0)) notify(freed_);
}

// The consumer sleeps on wake_cv_ in wait_for_work(), so a post has to signal that, not posted_ itself.
// consumer_waiting_ keeps the mutex off the path while the consumer is busy.
void Ring::wake() {
    posted_.fetch_add(1);
    if (consumer_waiting_.exchange(0)) {
        std::lock_guard<std::mutex> lock(wake_mutex_);
        wake_cv_.notify_all();
    }
}

void Ring::wait_for_work(int timeout_ms) {
    const std::uint32_t seen = posted_.load();
    consumer_waiting_.store(1);
    if (head_.load() != tail_.load()) {
        consumer_waiting_.store(0);
        return;
    }
    const WaitTimer timer;
    std::unique_lock<std::mutex> lock(wake_mutex_);
    const auto woken = [&] { return posted_.load() != seen || head_.load() != tail_.load(); };
    if (timeout_ms < 0) wake_cv_.wait(lock, woken);
    else wake_cv_.wait_for(lock, std::chrono::milliseconds(timeout_ms), woken);
    consumer_waiting_.store(0);
}

}
