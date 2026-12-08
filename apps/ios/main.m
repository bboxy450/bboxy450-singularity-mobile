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
#import <AVFoundation/AVFoundation.h>
#import <PhotosUI/PhotosUI.h>
#import <Speech/Speech.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

extern void bboxy450_ios_main(void);
extern void bboxy450_ios_open_url(const char *url);
// The seat screen's native inputs; see `mod shell` in src/mobile.rs.
extern void bboxy450_ios_image(const uint8_t *bytes, size_t len);
extern void bboxy450_ios_file(const char *name, const uint8_t *bytes, size_t len);
extern void bboxy450_ios_voice_text(const char *text, bool done);
extern void bboxy450_ios_voice_ended(const char *error);
extern void bboxy450_ios_keyboard(float height);
extern void bboxy450_ios_changed(void);
extern void bboxy450_ios_shell(bool (*is_dark)(void), void (*attach)(void), void (*voice)(bool));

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

static UIViewController *top_controller(void) {
    UIViewController *top = connected.keyWindow.rootViewController;
    if (top == nil) top = connected.windows.firstObject.rootViewController;
    while (top.presentedViewController != nil) top = top.presentedViewController;
    return top;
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

// ---- Voice: speech becomes the draft's text, recognised on the phone when it can be.

static AVAudioEngine *engine;
static SFSpeechAudioBufferRecognitionRequest *speech_request;
static SFSpeechRecognitionTask *speech_task;
static NSString *spoken;

static void voice_finish(NSString *error) {
    if (engine == nil && speech_task == nil) return;
    [engine stop];
    [engine.inputNode removeTapOnBus:0];
    [speech_request endAudio];
    [speech_task cancel];
    engine = nil;
    speech_request = nil;
    speech_task = nil;
    [AVAudioSession.sharedInstance setActive:NO
        withOptions:AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation error:nil];
    // The draft keeps what was heard, whether or not a final result arrived.
    bboxy450_ios_voice_text((spoken ?: @"").UTF8String, true);
    spoken = nil;
    bboxy450_ios_voice_ended(error.UTF8String);
}

static void voice_begin(void) {
    SFSpeechRecognizer *recognizer = [SFSpeechRecognizer new];
    if (recognizer == nil || !recognizer.isAvailable) {
        bboxy450_ios_voice_ended("Speech recognition is not available right now");
        return;
    }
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
    engine = [AVAudioEngine new];
    speech_request = [SFSpeechAudioBufferRecognitionRequest new];
    speech_request.shouldReportPartialResults = YES;
    speech_request.addsPunctuation = YES;
    if (recognizer.supportsOnDeviceRecognition) speech_request.requiresOnDeviceRecognition = YES;
    spoken = nil;
    SFSpeechAudioBufferRecognitionRequest *request = speech_request;
    AVAudioInputNode *input = engine.inputNode;
    AVAudioFormat *format = [input outputFormatForBus:0];
    if (format.sampleRate == 0 || format.channelCount == 0) {
        engine = nil;
        speech_request = nil;
        bboxy450_ios_voice_ended("No microphone input");
        return;
    }
    [input installTapOnBus:0 bufferSize:1024 format:format
                     block:^(AVAudioPCMBuffer *buffer, AVAudioTime *when) {
        [request appendAudioPCMBuffer:buffer];
    }];
    speech_task = [recognizer recognitionTaskWithRequest:request
        resultHandler:^(SFSpeechRecognitionResult *result, NSError *failure) {
        dispatch_async(dispatch_get_main_queue(), ^{
            if (request != speech_request) return;
            if (result != nil) {
                spoken = result.bestTranscription.formattedString;
                if (!result.isFinal) bboxy450_ios_voice_text(spoken.UTF8String, false);
            }
            if (failure != nil || result.isFinal) {
                // "No speech detected" ends a silent take; it is not a fault to report.
                BOOL quiet = failure == nil || spoken != nil || failure.code == 1110;
                voice_finish(quiet ? nil : failure.localizedDescription);
            }
        });
    }];
    [engine prepare];
    if (![engine startAndReturnError:&error]) {
        voice_finish(error.localizedDescription);
    }
}

static void shell_voice(bool start) {
    if (!start) {
        // Ending the audio lets the recogniser deliver its final text.
        if (speech_request != nil) {
            [engine stop];
            [engine.inputNode removeTapOnBus:0];
            [speech_request endAudio];
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC),
                           dispatch_get_main_queue(), ^{ voice_finish(nil); });
        }
        return;
    }
    [SFSpeechRecognizer requestAuthorization:^(SFSpeechRecognizerAuthorizationStatus status) {
        if (status != SFSpeechRecognizerAuthorizationStatusAuthorized) {
            dispatch_async(dispatch_get_main_queue(), ^{
                bboxy450_ios_voice_ended("Allow Speech Recognition for bboxy in Settings");
            });
            return;
        }
        [AVAudioApplication requestRecordPermissionWithCompletionHandler:^(BOOL granted) {
            dispatch_async(dispatch_get_main_queue(), ^{
                if (granted) {
                    voice_begin();
                } else {
                    bboxy450_ios_voice_ended("Allow the microphone for bboxy in Settings");
                }
            });
        }];
    }];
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
    bboxy450_ios_shell(shell_is_dark, shell_attach, shell_voice);
    bboxy450_ios_main();
    return 0;
}
