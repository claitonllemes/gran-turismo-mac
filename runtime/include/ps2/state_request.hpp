#pragma once

// Interface for asking the emulation thread to save or load a state from the UI thread: request_state_operation. And set_state_loaded, for hooks that
// must know that the memory is another one.

namespace ps2 {

// Queue a state operation from the UI thread. It runs after generated code has
// unwound, on the emulation thread. Only one request may be outstanding.
// The completion callback also runs on the emulation thread.
bool request_state_operation(bool loading, const char *path, void (*complete)(bool loading, bool success));

// `loaded` runs after every state that loads, however it was asked for, on the emulation thread and before the game goes on.
void set_state_loaded(void (*loaded)());

}
