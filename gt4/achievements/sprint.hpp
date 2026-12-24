#pragma once

// The time from a standstill to a speed (#379). The game keeps none for a Power & Speed test, so the test's own steps are watched, 60 a second, with its clock.

#include <optional>

namespace gt4::achievements {

class SprintTimer {
public:
    // One step: the test's clock in seconds, the car's speed and the speed to reach in meters per second. At the step that reaches it, the seconds since the
    // car last stood still. Once for each standstill.
    std::optional<float> step(float clock, float speed, float to) {
        std::optional<float> time;
        if (clock < clock_) forget(); // another run
        if (speed < kStill) {
            left_ = clock;
            stood_ = true;
        } else if (stood_ && speed >= to) {
            // The speed is reached between two steps.
            time = clock - (clock - clock_) * (speed - to) / (speed - speed_) - left_;
            stood_ = false;
        }
        clock_ = clock;
        speed_ = speed;
        return time;
    }

    // What came before no longer counts: the car has to stand still again.
    void forget() { stood_ = false; }

private:
    static constexpr float kStill = 0.05f; // under what a car has one step after it leaves (0.09 for a slow one)
    float clock_ = 0, speed_ = 0, left_ = 0;
    bool stood_ = false;
};

}
