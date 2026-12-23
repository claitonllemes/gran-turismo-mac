// The controller's Home / Guide button belongs to gt4-run, not to macOS (#120).
//
// macOS binds the Home button to a system gesture: a single press brings Apple's Games app forward (or the Game
// Overlay, for an app that declares itself a game). The game asks for the button with preferredSystemGestureState =
// GCSystemGestureStateDisabled on every controller, whichever SDL driver reads it, including controllers connected later.
//
// macOS 27 honors that request only when the per-app Home button setting in System Settings defers to the app; by
// default it keeps the button and ignores the request. The setting is stored per bundle identifier, which is why
// prep builds gt4-run inside an app bundle that shares the launcher's identifier: a bare executable has no setting at
// all. home_button() reads the setting and open_home_button_settings() opens Settings on it for the player.

#include "home_button.hpp"

#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#import <GameController/GameController.h>

#include <cstdio>

namespace runner {

namespace {

void claim(GCController *controller, const char *when) {
    int bound = 0, disabled = 0;
    for (NSString *name in controller.physicalInputProfile.buttons) {
        GCControllerButtonInput *button = controller.physicalInputProfile.buttons[name];
        if (!button.boundToSystemGesture) continue;
        ++bound;
        button.preferredSystemGestureState = GCSystemGestureStateDisabled;
        if (button.preferredSystemGestureState == GCSystemGestureStateDisabled) ++disabled;
    }
    const char *setting = "";
    switch (home_button()) {
    case HomeButton::game: setting = ", setting lets the game take it"; break;
    case HomeButton::system: setting = ", setting keeps it for macOS (System Settings, Game Controllers)"; break;
    case HomeButton::unknown: setting = ", no per-app setting"; break;
    }
    std::fprintf(stderr, "[home] %s controller \"%s\": %d of %d system-gesture buttons claimed%s\n", when, controller.vendorName.UTF8String ?: "?", disabled, bound, setting);
}

} // namespace

void claim_home_button() {
    static bool claimed = false;
    if (claimed) return;
    claimed = true;
    for (GCController *controller in GCController.controllers) claim(controller, "known");
    [NSNotificationCenter.defaultCenter addObserverForName:GCControllerDidConnectNotification object:nil queue:NSOperationQueue.mainQueue
                                                usingBlock:^(NSNotification *note) { claim(static_cast<GCController *>(note.object), "connected"); }];
}

HomeButton home_button() {
    if (@available(macOS 27.0, *)) {
        // Reading is only permitted while a controller is connected, and fails without a bundle identifier.
        if (GCController.controllers.count == 0) return HomeButton::unknown;
        GCControllerHomeButtonSettingsManager *settings = [[GCControllerHomeButtonSettingsManager alloc] init];
        NSError *error = nil;
        switch ([settings readControllerHomeButtonInAppActionWithError:&error]) {
        case GCControllerHomeButtonSettingInAppActionDefer:
        case GCControllerHomeButtonSettingInAppActionDisabled: return HomeButton::game;
        case GCControllerHomeButtonSettingInAppActionDefault: return HomeButton::system;
        default: return HomeButton::unknown;
        }
    }
    return HomeButton::unknown;
}

bool open_home_button_settings() {
    if (@available(macOS 27.0, *)) {
        GCControllerHomeButtonSettingsManager *settings = [[GCControllerHomeButtonSettingsManager alloc] init];
        NSError *error = nil;
        const BOOL opened = [settings openControllerHomeButtonSettingsForActivity:GCControllerHomeButtonSettingsCustomizeInAppActionActivity error:&error];
        if (!opened) std::fprintf(stderr, "[home] could not open the Home button settings: %s\n", error ? error.localizedDescription.UTF8String : "?");
        return opened;
    }
    return false;
}

std::string frontmost_app() {
    NSRunningApplication *app = NSWorkspace.sharedWorkspace.frontmostApplication;
    if (!app) return "none";
    NSString *name = app.bundleIdentifier ?: app.localizedName ?: @"?";
    return std::string(name.UTF8String) + " (pid " + std::to_string(app.processIdentifier) + ")";
}

void warm_key_events() {
    @autoreleasepool {
        for (const CGKeyCode code : {CGKeyCode{125}, CGKeyCode{11}})  // the down arrow (a function key: it goes through the menus) and B
            for (const bool down : {true, false}) {
                CGEventRef key = CGEventCreateKeyboardEvent(nullptr, code, down);
                if (!key) return;
                if (NSEvent *event = [NSEvent eventWithCGEvent:key]) [NSApp sendEvent:event];
                CFRelease(key);
            }
    }
}

} // namespace runner
