#pragma once

namespace runner {

// Takes the controller's Home / Guide button from the macOS system gesture so it only opens the in-game menu.
// Call on the main thread once SDL's game controller subsystem is up.
void claim_home_button();

} // namespace runner
