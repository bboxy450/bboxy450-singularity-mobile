// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

// UIKit owns layout and input. The document worker owns each WASM runtime.
extern void bboxy_doc_closed(uint64_t generation);

// Adapted from Apple's tap-to-reveal player interaction. The game still receives
// taps when the control is hidden. https://support.apple.com/guide/iphone/iphcc3587b5d/ios
@interface BboxyPlayerButton : UIButton
@property(nonatomic,strong) UIImageView *glyph;
@property uint64_t player;
@property CFTimeInterval lastGameTap;
@property(nonatomic) BOOL expanded;
- (void)reveal;
- (void)gameTapped;
@end

@implementation BboxyPlayerButton
- (instancetype)initWithFrame:(CGRect)frame {
    if ((self = [super initWithFrame:frame])) {
        self.glyph = [[UIImageView alloc] initWithFrame:CGRectMake(7, 7, 30, 30)];
        self.glyph.contentMode = UIViewContentModeCenter;
        self.glyph.tintColor = UIColor.whiteColor;
        self.glyph.backgroundColor = [UIColor colorWithWhite:0.06 alpha:0.76];
        self.glyph.layer.cornerRadius = 15;
        self.glyph.layer.borderWidth = 1 / UIScreen.mainScreen.scale;
        self.glyph.layer.borderColor = [UIColor colorWithWhite:1 alpha:0.38].CGColor;
        [self addSubview:self.glyph];
        self.expanded = NO;
        for (NSString *name in @[UIAccessibilityVoiceOverStatusDidChangeNotification,
                                 UIAccessibilitySwitchControlStatusDidChangeNotification]) {
            [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(accessChanged:) name:name object:nil];
        }
    }
    return self;
}
- (void)setExpanded:(BOOL)expanded {
    _expanded = expanded;
    self.accessibilityLabel = expanded ? @"Exit Fullscreen" : @"Fullscreen";
    NSString *symbol = expanded ? @"arrow.down.right.and.arrow.up.left" : @"arrow.up.left.and.arrow.down.right";
    self.glyph.image = [UIImage systemImageNamed:symbol withConfiguration:
        [UIImageSymbolConfiguration configurationWithPointSize:14 weight:UIImageSymbolWeightSemibold]];
}
- (void)setHighlighted:(BOOL)highlighted {
    [super setHighlighted:highlighted];
    self.glyph.transform = highlighted ? CGAffineTransformMakeScale(0.89, 0.89) : CGAffineTransformIdentity;
}
- (void)accessChanged:(NSNotification *)note { [self reveal]; }
- (void)didMoveToWindow {
    [super didMoveToWindow];
    if (self.window) [self reveal];
    else [NSObject cancelPreviousPerformRequestsWithTarget:self selector:@selector(fade) object:nil];
}
- (void)reveal {
    [NSObject cancelPreviousPerformRequestsWithTarget:self selector:@selector(fade) object:nil];
    [self.layer removeAllAnimations];
    self.alpha = 1;
    self.userInteractionEnabled = YES;
    if (self.window && !UIAccessibilityIsVoiceOverRunning() && !UIAccessibilityIsSwitchControlRunning())
        [self performSelector:@selector(fade) withObject:nil afterDelay:2.8];
}
- (void)gameTapped {
    CFTimeInterval now = CACurrentMediaTime();
    if (!self.userInteractionEnabled && now - self.lastGameTap > 0.6) [self reveal];
    self.lastGameTap = now;
}
- (void)fade {
    if (self.isTracking || UIAccessibilityIsVoiceOverRunning() || UIAccessibilityIsSwitchControlRunning()) {
        [self reveal];
        return;
    }
    self.userInteractionEnabled = NO;
    [UIView animateWithDuration:UIAccessibilityIsReduceMotionEnabled() ? 0 : 0.22 animations:^{ self.alpha = 0; }];
}
@end

@interface BboxyArtifactView : UIImageView
@property CGPoint pointer;
@property(nonatomic,strong) BboxyPlayerButton *control;
@property(nonatomic,strong) NSLayoutConstraint *aspect;
@property(nonatomic,weak) UIStackView *inlineGroup;
@property BOOL down;
@property BOOL tapped;
@property uint32_t key;
@end

@implementation BboxyArtifactView
- (BOOL)canBecomeFirstResponder { return YES; }
- (void)point:(UITouch *)touch {
    CGPoint point = [touch locationInView:self];
    CGSize size = self.image.size;
    if (size.width <= 0 || size.height <= 0) return;
    CGFloat scale = MIN(self.bounds.size.width / size.width, self.bounds.size.height / size.height);
    CGFloat w = MAX(1, size.width * scale), h = MAX(1, size.height * scale);
    self.pointer = CGPointMake((point.x - (self.bounds.size.width - w) / 2) / w,
                               (point.y - (self.bounds.size.height - h) / 2) / h);
}
- (void)touchesBegan:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {
    [self.control gameTapped];
    [self becomeFirstResponder]; [self point:touches.anyObject]; self.down = YES; self.tapped = YES;
}
- (void)touchesMoved:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event { [self point:touches.anyObject]; }
- (void)touchesEnded:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event { self.down = NO; }
- (void)touchesCancelled:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event { self.down = NO; }
- (void)pressesBegan:(NSSet<UIPress *> *)presses withEvent:(UIPressesEvent *)event {
    UIKey *key = presses.anyObject.key;
    switch (key.keyCode) {
        case UIKeyboardHIDUsageKeyboardReturnOrEnter: self.key = 13; break;
        case UIKeyboardHIDUsageKeyboardLeftArrow: self.key = 256; break;
        case UIKeyboardHIDUsageKeyboardRightArrow: self.key = 257; break;
        case UIKeyboardHIDUsageKeyboardUpArrow: self.key = 258; break;
        case UIKeyboardHIDUsageKeyboardDownArrow: self.key = 259; break;
        default: {
            NSString *text = key.charactersIgnoringModifiers.lowercaseString;
            if (text.length == 1) self.key = [text characterAtIndex:0];
            else [super pressesBegan:presses withEvent:event];
        }
    }
}
@end

@interface BboxyTaskDocument : UIViewController
@property uint64_t generation;
@property(nonatomic,strong) UIScrollView *scroll;
@property(nonatomic,strong) BboxyArtifactView *expanded;
@property(nonatomic,strong) UIView *fullscreen;
@property(nonatomic,strong) UIStackView *stack;
@property(nonatomic,strong) NSMutableDictionary<NSNumber *,BboxyArtifactView *> *artifacts;
@end

@implementation BboxyTaskDocument
- (void)close { [self dismissViewControllerAnimated:YES completion:nil]; }
- (void)viewDidDisappear:(BOOL)animated {
    [super viewDidDisappear:animated];
    if (self.isBeingDismissed || self.navigationController.isBeingDismissed || !self.view.window)
        bboxy_doc_closed(self.generation);
}
- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.systemBackgroundColor;
    self.navigationItem.rightBarButtonItem = [[UIBarButtonItem alloc] initWithBarButtonSystemItem:UIBarButtonSystemItemDone target:self action:@selector(close)];
    self.scroll = [[UIScrollView alloc] init]; self.scroll.translatesAutoresizingMaskIntoConstraints = NO;
    [self.view addSubview:self.scroll];
    self.stack = [[UIStackView alloc] init]; self.stack.axis = UILayoutConstraintAxisVertical; self.stack.spacing = 12;
    self.stack.translatesAutoresizingMaskIntoConstraints = NO;
    [self.scroll addSubview:self.stack];
    UILayoutGuide *safe = self.view.safeAreaLayoutGuide, *content = self.scroll.contentLayoutGuide;
    [NSLayoutConstraint activateConstraints:@[
        [self.scroll.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor], [self.scroll.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor],
        [self.scroll.topAnchor constraintEqualToAnchor:safe.topAnchor], [self.scroll.bottomAnchor constraintEqualToAnchor:safe.bottomAnchor],
        [self.stack.leadingAnchor constraintEqualToAnchor:content.leadingAnchor constant:16], [self.stack.trailingAnchor constraintEqualToAnchor:content.trailingAnchor constant:-16],
        [self.stack.topAnchor constraintEqualToAnchor:content.topAnchor constant:16], [self.stack.bottomAnchor constraintEqualToAnchor:content.bottomAnchor constant:-20],
        [self.stack.widthAnchor constraintEqualToAnchor:self.scroll.frameLayoutGuide.widthAnchor constant:-32]
    ]];
    self.artifacts = [NSMutableDictionary dictionary];
    UILabel *loading = [UILabel new]; loading.text = @"Loading task…"; [self.stack addArrangedSubview:loading];
}
- (void)restoreInline {
    BboxyArtifactView *view = self.expanded;
    if (!view) return;
    [view removeFromSuperview];
    [view.inlineGroup addArrangedSubview:view];
    view.aspect.active = YES;
    [self.fullscreen removeFromSuperview];
    self.fullscreen = nil;
    self.expanded = nil;
    view.control.expanded = NO;
    [view.control reveal];
    [view becomeFirstResponder];
}
- (void)expand:(NSNumber *)slot {
    BboxyArtifactView *view = self.artifacts[slot];
    if (!view || self.expanded) return;
    self.expanded = view;
    UIView *parent = self.navigationController.view;
    UIView *overlay = [[UIView alloc] initWithFrame:parent.bounds];
    overlay.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    overlay.backgroundColor = UIColor.blackColor;
    [parent addSubview:overlay];
    self.fullscreen = overlay;
    view.aspect.active = NO;
    [view removeFromSuperview];
    view.translatesAutoresizingMaskIntoConstraints = NO;
    [overlay addSubview:view];
    UILayoutGuide *safe = overlay.safeAreaLayoutGuide;
    [NSLayoutConstraint activateConstraints:@[
        [view.topAnchor constraintEqualToAnchor:safe.topAnchor],
        [view.bottomAnchor constraintEqualToAnchor:safe.bottomAnchor],
        [view.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor],
        [view.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor]
    ]];
    view.control.expanded = YES;
    [view.control reveal];
    [view becomeFirstResponder];
}
- (void)display:(NSArray *)sections {
    [self loadViewIfNeeded];
    [self restoreInline];
    [self.artifacts removeAllObjects];
    for (UIView *view in self.stack.arrangedSubviews) [view removeFromSuperview];
    for (NSDictionary *section in sections) {
        NSNumber *slot = section[@"artifact"];
        if (slot) {
            BboxyArtifactView *view = [BboxyArtifactView new];
            view.userInteractionEnabled = YES; view.isAccessibilityElement = NO;
            view.backgroundColor = UIColor.secondarySystemBackgroundColor;
            view.contentMode = UIViewContentModeScaleAspectFit;
            UIStackView *group = [UIStackView new];
            group.axis = UILayoutConstraintAxisVertical;
            __weak BboxyTaskDocument *document = self;
            BboxyPlayerButton *button = [[BboxyPlayerButton alloc] initWithFrame:CGRectZero];
            [button addAction:[UIAction actionWithHandler:^(__kindof UIAction *action) {
                if (document.expanded) [document restoreInline]; else [document expand:slot];
            }] forControlEvents:UIControlEventTouchUpInside];
            view.control = button;
            [view addSubview:button];
            button.translatesAutoresizingMaskIntoConstraints = NO;
            [NSLayoutConstraint activateConstraints:@[
                [button.widthAnchor constraintEqualToConstant:44], [button.heightAnchor constraintEqualToConstant:44],
                [button.topAnchor constraintEqualToAnchor:view.topAnchor], [button.trailingAnchor constraintEqualToAnchor:view.trailingAnchor]
            ]];
            [group addArrangedSubview:view];
            view.inlineGroup = group;
            [self.stack addArrangedSubview:group];
            view.aspect = [view.heightAnchor constraintEqualToAnchor:view.widthAnchor multiplier:240./384.];
            view.aspect.active = YES;
            self.artifacts[slot] = view;
        } else {
            UILabel *label = [UILabel new]; label.numberOfLines = 0; label.adjustsFontForContentSizeCategory = YES;
            NSString *text = section[@"text"] ?: @"";
            NSAttributedString *parsed = [[NSAttributedString alloc] initWithMarkdownString:text options:nil baseURL:nil error:NULL];
            label.font = [UIFont preferredFontForTextStyle:[text hasPrefix:@"#"] ? UIFontTextStyleHeadline : UIFontTextStyleBody];
            if (parsed) label.attributedText = parsed; else label.text = text;
            [self.stack addArrangedSubview:label];
        }
    }
}
@end

static __weak BboxyTaskDocument *visibleDocument;
void bboxy_doc_open(uint64_t g, const char *title) {
    BboxyTaskDocument *document = [BboxyTaskDocument new]; document.generation = g;
    document.title = [NSString stringWithUTF8String:title];
    visibleDocument = document;
    UINavigationController *nav = [[UINavigationController alloc] initWithRootViewController:document];
    nav.modalPresentationStyle = UIModalPresentationFullScreen;
    [top_controller() presentViewController:nav animated:YES completion:nil];
}
void bboxy_doc_sections(uint64_t g, const char *json) {
    NSData *data = [[NSString stringWithUTF8String:json] dataUsingEncoding:NSUTF8StringEncoding];
    NSArray *sections = [NSJSONSerialization JSONObjectWithData:data options:0 error:NULL];
    dispatch_async(dispatch_get_main_queue(), ^{
        if (visibleDocument.generation == g) [visibleDocument display:sections];
    });
}
bool bboxy_doc_input(uint64_t g, size_t slot, float *x, float *y, bool *down, bool *tap, uint32_t *key) {
    __block bool visible = false;
    dispatch_sync(dispatch_get_main_queue(), ^{
        BboxyTaskDocument *doc = visibleDocument;
        BboxyArtifactView *view = doc.artifacts[@(slot)];
        if (doc.generation != g || !view.window || UIApplication.sharedApplication.applicationState != UIApplicationStateActive) return;
        visible = doc.expanded ? doc.expanded == view : CGRectIntersectsRect([view convertRect:view.bounds toView:doc.scroll],doc.scroll.bounds);
        if (!visible) return;
        *x = view.pointer.x; *y = view.pointer.y; *down = view.down;
        *tap = view.tapped; view.tapped = NO; *key = view.key; view.key = 0;
    });
    return visible;
}
void bboxy_doc_frame(uint64_t g, size_t slot, const uint8_t *rgba, uint32_t w, uint32_t h) {
    @autoreleasepool {
        NSData *data = [NSData dataWithBytes:rgba length:(size_t)w*h*4];
        CGDataProviderRef provider = CGDataProviderCreateWithCFData((__bridge CFDataRef)data);
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGImageRef image = CGImageCreate(w,h,8,32,w*4,space,kCGImageAlphaLast|kCGBitmapByteOrder32Big,provider,NULL,false,kCGRenderingIntentDefault);
        if (image) {
            dispatch_sync(dispatch_get_main_queue(), ^{
                BboxyArtifactView *view = visibleDocument.artifacts[@(slot)];
                if (visibleDocument.generation != g || !view) return;
                CGFloat ratio = (CGFloat)h / w;
                if (fabs(view.aspect.multiplier - ratio) > 0.0001) {
                    view.aspect.active = NO;
                    view.aspect = [view.heightAnchor constraintEqualToAnchor:view.widthAnchor multiplier:ratio];
                    view.aspect.active = visibleDocument.expanded != view;
                }
                view.image = [UIImage imageWithCGImage:image];
            });
            CGImageRelease(image);
        }
        CGColorSpaceRelease(space); CGDataProviderRelease(provider);
    }
}
void bboxy_doc_error(uint64_t g, size_t slot, const char *message) {
    NSString *reason = [NSString stringWithUTF8String:message];
    dispatch_async(dispatch_get_main_queue(), ^{
        BboxyArtifactView *view = visibleDocument.artifacts[@(slot)];
        if (visibleDocument.generation != g || !view) return;
        UILabel *label = [[UILabel alloc] initWithFrame:view.bounds]; label.numberOfLines = 0; label.text = reason;
        label.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight; [view addSubview:label];
        view.accessibilityLabel = reason;
    });
}

typedef struct {
    __typeof__(&bboxy_doc_open) open;
    __typeof__(&bboxy_doc_sections) sections;
    __typeof__(&bboxy_doc_input) input;
    __typeof__(&bboxy_doc_frame) frame;
    __typeof__(&bboxy_doc_error) error;
} BboxyDocumentUI;
extern void bboxy_doc_register(BboxyDocumentUI callbacks);
