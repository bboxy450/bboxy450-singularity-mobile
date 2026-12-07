// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-Respectful-Slop-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

// iOS 27 traps an app that has not adopted the UIScene lifecycle, and winit
// 0.30 creates its UIWindow without a scene. Info.plist names this delegate;
// it hands every scene-less window (winit's) to the connected scene, including
// windows winit creates later, when the application becomes active.
// Inspired by Apple's UIScene adoption guide (TN3187):
// https://developer.apple.com/documentation/technotes/tn3187-migrating-to-the-uikit-scene-based-life-cycle
#import <UIKit/UIKit.h>

extern void bboxy450_ios_main(void);
extern void bboxy450_ios_open_url(const char *url);

// A bboxy://pair?... link (the Mac's pairing QR code, read by the Camera) pairs the app.
static void open_urls(NSSet<UIOpenURLContext *> *contexts) {
    for (UIOpenURLContext *context in contexts) {
        bboxy450_ios_open_url(context.URL.absoluteString.UTF8String);
    }
}

@interface BboxySceneDelegate : UIResponder <UIWindowSceneDelegate>
@end

static UIWindowScene *connected;

static void adopt(id object) {
    if (connected == nil || ![object isKindOfClass:[UIWindow class]]) return;
    UIWindow *window = object;
    if (window.windowScene == nil) {
        window.windowScene = connected;
        [window makeKeyAndVisible];
    }
}

@implementation BboxySceneDelegate
- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session
      options:(UISceneConnectionOptions *)options {
    if (![scene isKindOfClass:[UIWindowScene class]]) return;
    connected = (UIWindowScene *)scene;
    open_urls(options.URLContexts);
    // winit creates and shows its window on UIApplicationDidBecomeActiveNotification,
    // after the scene connects; showing it posts this notification with the window.
    [NSNotificationCenter.defaultCenter addObserverForName:UIWindowDidBecomeVisibleNotification
        object:nil queue:nil usingBlock:^(NSNotification *note) { adopt(note.object); }];
}
- (void)scene:(UIScene *)scene openURLContexts:(NSSet<UIOpenURLContext *> *)contexts {
    open_urls(contexts);
}
- (void)sceneDidDisconnect:(UIScene *)scene {
    if (scene == connected) connected = nil;
}
@end

int main(void) {
    bboxy450_ios_main();
    return 0;
}
