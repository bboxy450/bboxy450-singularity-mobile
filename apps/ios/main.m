// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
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
#import <AVFoundation/AVFoundation.h>
#import <PhotosUI/PhotosUI.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

extern void bboxy450_ios_main(void);
extern void bboxy450_ios_cartridge(const char *name, const uint8_t *bytes, size_t len);
extern void bboxy450_ios_open_url(const char *url);
// The seat screen's native inputs; see `mod shell` in src/mobile.rs.
extern void bboxy450_ios_image(const uint8_t *bytes, size_t len);
extern void bboxy450_ios_file(const char *name, const uint8_t *bytes, size_t len);
extern void bboxy450_ios_level(float db);
extern void bboxy450_ios_voice_wav(const uint8_t *bytes, size_t len);
extern void bboxy450_ios_voice_ended(const char *error);
extern void bboxy450_ios_keyboard(float height);
extern void bboxy450_ios_changed(void);
typedef struct { uint64_t player; float x, y; bool expanded; } BboxyPlayerSite;
extern void bboxy450_ios_toggle_player(uint64_t player, bool expanded);
extern void bboxy450_ios_shell(bool (*is_dark)(void), void (*attach)(void), void (*voice)(bool), void (*paste_focus)(uint64_t),
                                void (*paste_menu)(float, float), void (*players)(const BboxyPlayerSite *, size_t, uint64_t));

// A bboxy://pair?... link (the Mac's pairing QR code, read by the Camera) pairs the app.
static void open_document(NSURL *url) {
    if (!url.isFileURL) {
        bboxy450_ios_open_url(url.absoluteString.UTF8String);
        return;
    }
    if (![url.pathExtension.lowercaseString isEqualToString:@"wasm"]) return;
    static dispatch_queue_t files;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ files = dispatch_queue_create("bboxy.artifact.files", DISPATCH_QUEUE_SERIAL); });
    dispatch_async(files, ^{
        BOOL scoped = [url startAccessingSecurityScopedResource];
        NSFileHandle *file = [NSFileHandle fileHandleForReadingFromURL:url error:nil];
        NSUInteger limit = 16 * 1024 * 1024;
        NSData *data = [file readDataUpToLength:limit+1 error:nil];
        [file closeAndReturnError:nil];
        if (scoped) [url stopAccessingSecurityScopedResource];
        if (data.length > limit) data = nil;
        bboxy450_ios_cartridge(url.lastPathComponent.UTF8String, data.bytes, data.length);
    });
}

static void open_urls(NSSet<UIOpenURLContext *> *contexts) {
    for (UIOpenURLContext *context in contexts) open_document(context.URL);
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

static UIViewController *top_controller(void) {
    UIViewController *top = connected.keyWindow.rootViewController;
    if (top == nil) top = connected.windows.firstObject.rootViewController;
    while (top.presentedViewController != nil) top = top.presentedViewController;
    return top;
}

#import "TaskDocument.h"

// winit supplies visible player bounds in window points. UIKit owns the buttons,
// their accessibility, and the fade even when a cartridge is waiting for a frame.
static void shell_players(const BboxyPlayerSite *sites, size_t count, uint64_t reveal) {
    static NSMutableArray<BboxyPlayerButton *> *buttons;
    if (!buttons && count) buttons = [NSMutableArray array];
    UIWindow *window = connected.keyWindow ?: connected.windows.firstObject;
    UIView *host = window.rootViewController.view;
    for (NSUInteger i = 0; i < count; i++) {
        BboxyPlayerButton *button;
        if (i < buttons.count) button = buttons[i];
        else {
            button = [[BboxyPlayerButton alloc] initWithFrame:CGRectZero];
            [button addAction:[UIAction actionWithHandler:^(__kindof UIAction *action) {
                BboxyPlayerButton *sender = action.sender;
                bboxy450_ios_toggle_player(sender.player, sender.expanded);
            }] forControlEvents:UIControlEventTouchUpInside];
            [buttons addObject:button];
        }
        const BboxyPlayerSite site = sites[i];
        BOOL changed = button.player != site.player || button.expanded != site.expanded;
        if (changed) {
            button.player = site.player;
            button.expanded = site.expanded;
        }
        if (button.superview != host && host) [host addSubview:button];
        CGRect frame = [host convertRect:CGRectMake(site.x, site.y, 44, 44) fromView:window];
        if (site.expanded) frame.origin.y = MAX(frame.origin.y, host.safeAreaInsets.top);
        if (!CGRectEqualToRect(frame, button.frame)) button.frame = frame;
        if (changed) [button reveal];
        else if (reveal == site.player) [button gameTapped];
    }
    while (buttons.count > count) {
        [buttons.lastObject removeFromSuperview];
        [buttons removeLastObject];
    }
}

// UIKit supplies clipboard access for the button the operator taps.
extern void bboxy450_ios_paste(uint64_t focus, const uint8_t *bytes, size_t count);

@interface BboxyPasteTarget : NSObject <UIPasteConfigurationSupporting>
@property(nonatomic,copy) UIPasteConfiguration *pasteConfiguration;
@property(nonatomic,weak) UIViewController *controller;
@property(nonatomic,strong) UIPasteControl *control;
@property(nonatomic,strong) UIKeyCommand *shortcut;
@property(nonatomic) uint64_t focus;
@end

static BboxyPasteTarget *draftPaste;

static void deliver_paste(BboxyPasteTarget *target, NSString *text) {
    if (!target || target != draftPaste || target.controller.presentedViewController || !text.length) return;
    NSData *data = [text dataUsingEncoding:NSUTF8StringEncoding];
    bboxy450_ios_paste(target.focus, data.bytes, data.length);
}

@implementation BboxyPasteTarget
- (BOOL)canPasteItemProviders:(NSArray<NSItemProvider *> *)providers {
    for (NSItemProvider *provider in providers) {
        if ([provider canLoadObjectOfClass:NSString.class]) return YES;
    }
    return NO;
}

- (void)pasteItemProviders:(NSArray<NSItemProvider *> *)providers {
    [self.control removeFromSuperview];
    for (NSItemProvider *provider in providers) {
        if (![provider canLoadObjectOfClass:NSString.class]) continue;
        [provider loadObjectOfClass:NSString.class completionHandler:^(id<NSItemProviderReading> value, NSError *error) {
            if (![value isKindOfClass:NSString.class]) return;
            dispatch_async(dispatch_get_main_queue(), ^{ deliver_paste(self, (NSString *)value); });
        }];
        break;
    }
}
@end

@interface UIViewController (BboxyDraftPaste)
- (void)bboxyPasteDraft:(UIKeyCommand *)command;
@end
@implementation UIViewController (BboxyDraftPaste)
- (void)bboxyPasteDraft:(UIKeyCommand *)command {
    if (draftPaste.controller != self || self.presentedViewController) return;
    [draftPaste.control removeFromSuperview];
    deliver_paste(draftPaste, UIPasteboard.generalPasteboard.string);
}
@end

static void shell_paste_focus(uint64_t focus) {
    [draftPaste.controller removeKeyCommand:draftPaste.shortcut];
    [draftPaste.control removeFromSuperview];
    draftPaste = nil;
    if (!focus) return;
    UIWindow *window = connected.keyWindow ?: connected.windows.firstObject;
    UIViewController *controller = window.rootViewController;
    if (!controller) return;
    draftPaste = [BboxyPasteTarget new];
    draftPaste.focus = focus;
    draftPaste.controller = controller;
    draftPaste.pasteConfiguration = [[UIPasteConfiguration alloc] initWithAcceptableTypeIdentifiers:@[UTTypePlainText.identifier]];
    draftPaste.shortcut = [UIKeyCommand keyCommandWithInput:@"v" modifierFlags:UIKeyModifierCommand action:@selector(bboxyPasteDraft:)];
    draftPaste.shortcut.wantsPriorityOverSystemBehavior = YES;
    [controller addKeyCommand:draftPaste.shortcut];
}

static void shell_paste_menu(float x, float y) {
    UIViewController *controller = draftPaste.controller;
    if (!controller || controller.presentedViewController) return;
    if (!draftPaste.control) {
        UIPasteControlConfiguration *config = [UIPasteControlConfiguration new];
        config.displayMode = UIPasteControlDisplayModeIconAndLabel;
        draftPaste.control = [[UIPasteControl alloc] initWithConfiguration:config];
        draftPaste.control.target = draftPaste;
        [draftPaste.control sizeToFit];
    }
    UIView *view = controller.view;
    CGSize size = draftPaste.control.bounds.size;
    size = CGSizeMake(MAX(96, size.width), MAX(44, size.height));
    CGRect safe = UIEdgeInsetsInsetRect(view.bounds, view.safeAreaInsets);
    draftPaste.control.frame = CGRectMake(
        MAX(CGRectGetMinX(safe), MIN(x - size.width / 2, CGRectGetMaxX(safe) - size.width)),
        MAX(CGRectGetMinY(safe), y - size.height - 8), size.width, size.height);
    [view addSubview:draftPaste.control];
}

static bool shell_is_dark(void) {
    UITraitCollection *traits = connected != nil ? connected.traitCollection
                                                 : UIScreen.mainScreen.traitCollection;
    return traits.userInterfaceStyle != UIUserInterfaceStyleLight;
}

// ---- Attachments: a picked image goes to the view as PNG, any other file as bytes.

// The harness admits PNG up to 16 MiB; a photo is drawn down to 1600 points on its
// long side to fit well inside it and to cross a phone connection quickly.
static void send_image(UIImage *image) {
    if (image == nil) return;
    CGFloat longest = MAX(image.size.width, image.size.height) * image.scale;
    CGFloat ratio = longest > 1600 ? 1600 / longest : 1;
    CGSize size = CGSizeMake(floor(image.size.width * image.scale * ratio),
                             floor(image.size.height * image.scale * ratio));
    UIGraphicsImageRendererFormat *format = [UIGraphicsImageRendererFormat defaultFormat];
    format.scale = 1;
    // Eight bits a channel and no alpha: a wide-colour photo is otherwise several times larger.
    format.preferredRange = UIGraphicsImageRendererFormatRangeStandard;
    format.opaque = YES;
    UIGraphicsImageRenderer *renderer =
        [[UIGraphicsImageRenderer alloc] initWithSize:size format:format];
    NSData *png = [renderer PNGDataWithActions:^(UIGraphicsImageRendererContext *context) {
        [image drawInRect:CGRectMake(0, 0, size.width, size.height)];
    }];
    dispatch_async(dispatch_get_main_queue(), ^{
        bboxy450_ios_image(png.bytes, png.length);
    });
}

@interface BboxyPicker : NSObject <PHPickerViewControllerDelegate, UIDocumentPickerDelegate>
@end

@implementation BboxyPicker
- (void)picker:(PHPickerViewController *)picker
    didFinishPicking:(NSArray<PHPickerResult *> *)results {
    [picker dismissViewControllerAnimated:YES completion:nil];
    for (PHPickerResult *result in results) {
        if (![result.itemProvider canLoadObjectOfClass:UIImage.class]) continue;
        [result.itemProvider loadObjectOfClass:UIImage.class
                             completionHandler:^(id object, NSError *error) {
            if ([object isKindOfClass:UIImage.class]) send_image(object);
        }];
    }
}
- (void)documentPicker:(UIDocumentPickerViewController *)controller
    didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    for (NSURL *url in urls) {
        NSData *data = [NSData dataWithContentsOfURL:url];
        if (data == nil) continue;
        UTType *type = [UTType typeWithFilenameExtension:url.pathExtension];
        UIImage *image = [type conformsToType:UTTypeImage] ? [UIImage imageWithData:data] : nil;
        if (image != nil) {
            send_image(image);
        } else {
            bboxy450_ios_file(url.lastPathComponent.UTF8String, data.bytes, data.length);
        }
    }
}
@end

static BboxyPicker *picker_delegate;

static void shell_attach(void) {
    UIViewController *top = top_controller();
    if (top == nil) return;
    if (picker_delegate == nil) picker_delegate = [BboxyPicker new];
    UIAlertController *sheet =
        [UIAlertController alertControllerWithTitle:nil message:nil
                                     preferredStyle:UIAlertControllerStyleActionSheet];
    [sheet addAction:[UIAlertAction actionWithTitle:@"Photos and screenshots"
                                              style:UIAlertActionStyleDefault
                                            handler:^(UIAlertAction *action) {
        PHPickerConfiguration *config = [PHPickerConfiguration new];
        config.filter = PHPickerFilter.imagesFilter;
        config.selectionLimit = 4;
        PHPickerViewController *photos =
            [[PHPickerViewController alloc] initWithConfiguration:config];
        photos.delegate = picker_delegate;
        [top_controller() presentViewController:photos animated:YES completion:nil];
    }]];
    [sheet addAction:[UIAlertAction actionWithTitle:@"Files"
                                              style:UIAlertActionStyleDefault
                                            handler:^(UIAlertAction *action) {
        UIDocumentPickerViewController *files =
            [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:@[UTTypeItem]
                                                                        asCopy:YES];
        files.delegate = picker_delegate;
        files.allowsMultipleSelection = YES;
        [top_controller() presentViewController:files animated:YES completion:nil];
    }]];
    [sheet addAction:[UIAlertAction actionWithTitle:@"Cancel"
                                              style:UIAlertActionStyleCancel handler:nil]];
    [top presentViewController:sheet animated:YES completion:nil];
}

// ---- Voice: a recording goes to the Mac, which turns it into text (whisper.cpp).

static AVAudioRecorder *recorder;
static NSTimer *meter;
static NSUInteger requestID;
static void shell_voice(bool start);

static NSURL *voice_file(void) {
    return [NSURL fileURLWithPath:[NSTemporaryDirectory()
                                      stringByAppendingPathComponent:@"voice.wav"]];
}

static void voice_begin(void) {
    NSError *error = nil;
    AVAudioSession *session = AVAudioSession.sharedInstance;
    [session setCategory:AVAudioSessionCategoryRecord mode:AVAudioSessionModeMeasurement
                 options:AVAudioSessionCategoryOptionDuckOthers error:&error];
    if (error == nil) {
        [session setActive:YES
               withOptions:AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation error:&error];
    }
    if (error != nil) {
        bboxy450_ios_voice_ended(error.localizedDescription.UTF8String);
        return;
    }
    // The form every speech backend reads: 16 kHz, mono, 16-bit PCM.
    NSDictionary *settings = @{
        AVFormatIDKey: @(kAudioFormatLinearPCM),
        AVSampleRateKey: @16000,
        AVNumberOfChannelsKey: @1,
        AVLinearPCMBitDepthKey: @16,
        AVLinearPCMIsFloatKey: @NO,
        AVLinearPCMIsBigEndianKey: @NO,
    };
    recorder = [[AVAudioRecorder alloc] initWithURL:voice_file() settings:settings error:&error];
    recorder.meteringEnabled = YES;
    // Ten minutes is the Mac's limit for one recording.
    if (recorder == nil || ![recorder recordForDuration:600]) {
        recorder = nil;
        [AVAudioSession.sharedInstance setActive:NO error:NULL];
        bboxy450_ios_voice_ended((error.localizedDescription ?: @"No microphone input").UTF8String);
        return;
    }
    meter = [NSTimer scheduledTimerWithTimeInterval:0.045 repeats:YES block:^(NSTimer *tick) {
        if (!recorder.recording) { shell_voice(false); return; }
        [recorder updateMeters];
        bboxy450_ios_level([recorder averagePowerForChannel:0]);
    }];
}

static void shell_voice(bool start) {
    NSUInteger generation = ++requestID;
    if (!start) {
        [meter invalidate];
        meter = nil;
        if (recorder == nil) { bboxy450_ios_voice_ended(NULL); return; }
        [recorder stop];
        recorder = nil;
        [AVAudioSession.sharedInstance setActive:NO
            withOptions:AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation error:nil];
        NSData *data = [NSData dataWithContentsOfURL:voice_file()];
        [NSFileManager.defaultManager removeItemAtURL:voice_file() error:nil];
        bboxy450_ios_voice_wav(data.bytes, data.length);
        return;
    }
    [AVAudioApplication requestRecordPermissionWithCompletionHandler:^(BOOL granted) {
        dispatch_async(dispatch_get_main_queue(), ^{
            if (generation != requestID) return;
            if (granted) {
                voice_begin();
            } else {
                bboxy450_ios_voice_ended("Allow microphone access for Singularity in Settings");
            }
        });
    }];
}

@implementation BboxySceneDelegate
- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session
      options:(UISceneConnectionOptions *)options {
    if (![scene isKindOfClass:[UIWindowScene class]]) return;
    connected = (UIWindowScene *)scene;
    open_urls(options.URLContexts);
#if TARGET_OS_SIMULATOR
    NSString *fixture = NSProcessInfo.processInfo.environment[@"BBOXY_OPEN_WASM_FIXTURE"];
    if (fixture && [fixture isEqualToString:fixture.lastPathComponent]) {
        NSURL *docs = [NSFileManager.defaultManager URLsForDirectory:NSDocumentDirectory inDomains:NSUserDomainMask].firstObject;
        open_document([docs URLByAppendingPathComponent:fixture]);
    }
#endif
    // winit creates and shows its window on UIApplicationDidBecomeActiveNotification,
    // after the scene connects; showing it posts this notification with the window.
    [NSNotificationCenter.defaultCenter addObserverForName:UIWindowDidBecomeVisibleNotification
        object:nil queue:nil usingBlock:^(NSNotification *note) { adopt(note.object); }];
    // The view ends above the keyboard: report where the keyboard's top edge is.
    [NSNotificationCenter.defaultCenter addObserverForName:UIKeyboardWillChangeFrameNotification
        object:nil queue:nil usingBlock:^(NSNotification *note) {
        CGRect frame = [note.userInfo[UIKeyboardFrameEndUserInfoKey] CGRectValue];
        CGFloat screen = connected.screen.bounds.size.height;
        bboxy450_ios_keyboard((float)MAX(0, screen - frame.origin.y));
    }];
    [NSNotificationCenter.defaultCenter addObserverForName:UIKeyboardWillHideNotification
        object:nil queue:nil usingBlock:^(NSNotification *note) { bboxy450_ios_keyboard(0); }];
    // Light and dark follow the system; the app reads the style on its next pump.
    [connected registerForTraitChanges:@[UITraitUserInterfaceStyle.class]
        withHandler:^(id<UITraitEnvironment> environment, UITraitCollection *previous) {
        bboxy450_ios_changed();
    }];
}
- (void)scene:(UIScene *)scene openURLContexts:(NSSet<UIOpenURLContext *> *)contexts {
    open_urls(contexts);
}
- (void)sceneDidDisconnect:(UIScene *)scene {
    if (scene == connected) connected = nil;
}
@end

int main(void) {
    bboxy_doc_register((BboxyDocumentUI){bboxy_doc_open, bboxy_doc_sections, bboxy_doc_input, bboxy_doc_frame, bboxy_doc_error});
    bboxy450_ios_shell(shell_is_dark, shell_attach, shell_voice, shell_paste_focus, shell_paste_menu, shell_players);
    bboxy450_ios_main();
    return 0;
}
