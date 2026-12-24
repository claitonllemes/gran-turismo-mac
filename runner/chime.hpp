#pragma once

// The sound of an achievement's notice (#377): two soft bell notes made by our own code, so there is no recording and no license to carry.

#include <cstddef>
#include <cstdint>

namespace runner {

// Starts it, from any thread.
void play_chime();

// True from play_chime until its last sample was added. The audio sink's thread, like mix_chime.
bool chiming();

// Adds the next `frames` of it to 48 kHz stereo samples, at the game's volume in percent.
void mix_chime(std::int16_t *stereo, std::size_t frames, int volume);

}
