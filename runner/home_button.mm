// The controller's Home / Guide button belongs to gt4-run, not to macOS.
//
// macOS binds the Home button to a system gesture (Launchpad, the Games overlay). While it stays bound, pressing it
// opens the in-game menu (SDL still reports SDL_CONTROLLER_BUTTON_GUIDE) and then macOS runs the gesture, which takes
// focus away from the game window and brings the launcher forward. SDL only turns the gesture off for the controllers
// its MFi driver opens; an Xbox controller goes to SDL's HIDAPI driver, so its Home button kept the gesture. This
// turns it off on every GCController, whichever SDL driver reads it, including controllers connected later.

#include "home_button.hpp"

#import <Foundation/Foundation.h>
#import <GameController/GameController.h>

namespace runner {

namespace {

void claim(GCController *controller) {
    for (NSString *name in controller.physicalInputProfile.buttons) {
        GCControllerButtonInput *button = controller.physicalInputProfile.buttons[name];
        if (button.boundToSystemGesture) button.preferredSystemGestureState = GCSystemGestureStateDisabled;
    }
}

} // namespace

void claim_home_button() {
    static bool claimed = false;
    if (claimed) return;
    claimed = true;
    for (GCController *controller in GCController.controllers) claim(controller);
    [NSNotificationCenter.defaultCenter addObserverForName:GCControllerDidConnectNotification
                                                    object:nil
                                                     queue:NSOperationQueue.mainQueue
                                                usingBlock:^(NSNotification *note) {
                                                    claim(static_cast<GCController *>(note.object));
                                                }];
}

} // namespace runner
