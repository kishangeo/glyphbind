// Glyphbind on iPhone and iPad: what only UIKit can do. The system's document picker and "save
// to" screen, documents handed over by other apps, sharing, printing, the keyboard, the clipboard,
// the document scanner and the voice. The Rust side (src/mobile/ios.rs) calls the gb_ functions, all on the main
// thread, and takes the answers with gb_poll; glyphbind_wake tells it that there is one.
// Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

#import <AVFAudio/AVFAudio.h>
#import <UIKit/UIKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <VisionKit/VisionKit.h>

extern void glyphbind_wake(void);

// Events for the app, one string each: a kind, then its lines.
static NSMutableArray<NSString *> *events;

static void send(NSString *event) {
    [events addObject:event];
    glyphbind_wake();
}

static UIWindow *mainWindow(void) {
    UIWindow *any = nil;
    for (UIScene *scene in UIApplication.sharedApplication.connectedScenes) {
        if (![scene isKindOfClass:UIWindowScene.class]) continue;
        for (UIWindow *w in ((UIWindowScene *)scene).windows) {
            if (w.isKeyWindow) return w;
            if (!any) any = w;
        }
    }
    return any;
}

// The screen on top: a picker cannot be shown from one that is covered.
static UIViewController *topScreen(void) {
    UIViewController *c = mainWindow().rootViewController;
    while (c.presentedViewController && !c.presentedViewController.isBeingDismissed) c = c.presentedViewController;
    return c;
}

// MARK: Addresses
// A document's address: a bookmark, which carries the permission to read and write it across
// restarts, then its path, which stays the same each time the same document is chosen.

static NSString *addressOf(NSURL *url) {
    BOOL open = [url startAccessingSecurityScopedResource];
    NSData *mark = [url bookmarkDataWithOptions:0 includingResourceValuesForKeys:nil relativeToURL:nil error:nil];
    if (open) [url stopAccessingSecurityScopedResource];
    NSString *path = [url.path stringByAddingPercentEncodingWithAllowedCharacters:NSCharacterSet.URLPathAllowedCharacterSet] ?: @"";
    return [NSString stringWithFormat:@"%@ %@", mark ? [mark base64EncodedStringWithOptions:0] : @"-", path];
}

static NSURL *urlOf(const char *address) {
    NSArray<NSString *> *parts = [@(address) componentsSeparatedByString:@" "];
    NSData *mark = [[NSData alloc] initWithBase64EncodedString:parts.firstObject options:0];
    NSURL *url = nil;
    if (mark.length) url = [NSURL URLByResolvingBookmarkData:mark options:0 relativeToURL:nil bookmarkDataIsStale:nil error:nil];
    if (!url && parts.count > 1) url = [NSURL fileURLWithPath:parts[1].stringByRemovingPercentEncoding ?: @""];
    return url;
}

// MARK: The keyboard

// Keys of a real keyboard: "key", then the key's USB code and the modifiers held.
static void sendKey(UIKey *key) {
    UIKeyModifierFlags f = key.modifierFlags;
    int held = (f & UIKeyModifierShift ? 1 : 0) | (f & UIKeyModifierControl ? 2 : 0) | (f & UIKeyModifierAlternate ? 4 : 0) | (f & UIKeyModifierCommand ? 8 : 0);
    send([NSString stringWithFormat:@"key\n%ld %d", (long)key.keyCode, held]);
}

/// Takes the keys of a real keyboard while no text field is edited (page keys, shortcuts).
@interface GBKeys : UIView
@end

@implementation GBKeys
- (BOOL)canBecomeFirstResponder {
    return YES;
}
- (void)pressesBegan:(NSSet<UIPress *> *)presses withEvent:(UIPressesEvent *)event {
    BOOL taken = NO;
    for (UIPress *p in presses) {
        if (!p.key) continue;
        sendKey(p.key);
        taken = YES;
    }
    if (!taken) [super pressesBegan:presses withEvent:event];
}
@end

/// An invisible text view the keyboard writes to; every change goes to the app as an event. A
/// text view (not just UIKeyInput) brings corrections, dictation and Chinese or Japanese input.
@interface GBTyping : UITextView <UITextViewDelegate>
@property(nonatomic, copy) NSString *before;
@end

@implementation GBTyping
- (void)restart {
    self.text = @"";
    self.before = @"";
}

// Nothing typed since the field was tapped: Delete still works on the app's own text.
- (void)deleteBackward {
    if (self.text.length == 0) {
        send(@"erase\n1");
    } else {
        [super deleteBackward];
    }
}

- (BOOL)textView:(UITextView *)view shouldChangeTextInRange:(NSRange)range replacementText:(NSString *)text {
    if (![text isEqualToString:@"\n"]) return YES;
    [self restart];
    send(@"enter");
    return NO;
}

- (void)textViewDidChange:(UITextView *)view {
    NSString *old = self.before ?: @"", *now = self.text;
    NSUInteger same = 0, most = MIN(old.length, now.length);
    while (same < most && [old characterAtIndex:same] == [now characterAtIndex:same]) same++;
    // Never half of an emoji.
    if (same > 0 && CFStringIsSurrogateHighCharacter([old characterAtIndex:same - 1])) same--;
    NSString *gone = [old substringFromIndex:same];
    NSUInteger letters = [gone lengthOfBytesUsingEncoding:NSUTF32StringEncoding] / 4;
    if (letters) send([NSString stringWithFormat:@"erase\n%lu", (unsigned long)letters]);
    if (same < now.length) send([@"text\n" stringByAppendingString:[now substringFromIndex:same]]);
    self.before = now;
    if (now.length > 400 && !self.markedTextRange && [now hasSuffix:@" "]) [self restart];
}

- (void)pressesBegan:(NSSet<UIPress *> *)presses withEvent:(UIPressesEvent *)event {
    for (UIPress *p in presses) {
        UIKeyboardHIDUsage k = p.key ? p.key.keyCode : 0;
        BOOL command = p.key && (p.key.modifierFlags & (UIKeyModifierCommand | UIKeyModifierControl));
        BOOL moves = (k >= UIKeyboardHIDUsageKeyboardHome && k <= UIKeyboardHIDUsageKeyboardUpArrow) || k == UIKeyboardHIDUsageKeyboardEscape || k == UIKeyboardHIDUsageKeyboardTab;
        // (Pasting is left to the system, which then does not ask for permission.)
        if (moves || (command && k != UIKeyboardHIDUsageKeyboardV)) {
            sendKey(p.key);
            [self restart];
            return;
        }
    }
    [super pressesBegan:presses withEvent:event];
}

- (void)done {
    send(@"done");
}
@end

// Reading aloud has ended: other apps' music is as loud as before.
static void quiet(void) {
    [AVAudioSession.sharedInstance setActive:NO withOptions:AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation error:nil];
}

// MARK: The app's delegate

@interface GBGlue : NSObject <UIApplicationDelegate, UIDocumentPickerDelegate, VNDocumentCameraViewControllerDelegate, AVSpeechSynthesizerDelegate>
@property(nonatomic, strong) UIWindow *window;
@property(nonatomic) BOOL exporting;
@property(nonatomic) CGRect keyboard;
@property(nonatomic, strong) GBTyping *typing;
@property(nonatomic, strong) GBKeys *keys;
@property(nonatomic, strong) AVSpeechSynthesizer *voice;
@end

static GBGlue *glue;

@implementation GBGlue
- (void)launched:(NSNotification *)n {
    UIApplication.sharedApplication.delegate = self;
    NSURL *url = n.userInfo[UIApplicationLaunchOptionsURLKey];
    if (url.isFileURL) send([@"open\n" stringByAppendingString:addressOf(url)]);
}

- (BOOL)application:(UIApplication *)app openURL:(NSURL *)url options:(NSDictionary<UIApplicationOpenURLOptionsKey, id> *)options {
    if (!url.isFileURL) return NO;
    send([@"open\n" stringByAppendingString:addressOf(url)]);
    return YES;
}

- (void)away:(NSNotification *)n {
    send(@"away");
}

- (void)back:(NSNotification *)n {
    send(@"back");
    // (A moment later: at the start the window is made after this.)
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!self.typing.isFirstResponder) [self listen];
    });
}

- (void)keyboardMoved:(NSNotification *)n {
    self.keyboard = [n.userInfo[UIKeyboardFrameEndUserInfoKey] CGRectValue];
    glyphbind_wake();
}

// The invisible views are made once there is a window to put them in.
- (void)listen {
    UIView *root = mainWindow().rootViewController.view;
    if (!root) return;
    if (!self.keys) {
        self.keys = [[GBKeys alloc] initWithFrame:CGRectZero];
        [root addSubview:self.keys];
    }
    [self.keys becomeFirstResponder];
}

- (void)type {
    UIView *root = mainWindow().rootViewController.view;
    if (!root) return;
    GBTyping *t = self.typing;
    if (!t) {
        t = self.typing = [[GBTyping alloc] initWithFrame:CGRectMake(0, 0, 1, 1)];
        t.delegate = t;
        t.alpha = 0.02;
        t.tintColor = UIColor.clearColor;
        t.textColor = UIColor.clearColor;
        t.backgroundColor = UIColor.clearColor;
        t.isAccessibilityElement = NO;
        // DOIs, formulas and code are typed here: nothing is changed behind the user's back
        // except spelling, which the keyboard shows.
        t.autocapitalizationType = UITextAutocapitalizationTypeNone;
        t.smartQuotesType = UITextSmartQuotesTypeNo;
        t.smartDashesType = UITextSmartDashesTypeNo;
        t.smartInsertDeleteType = UITextSmartInsertDeleteTypeNo;
        UIPasteControlConfiguration *look = [UIPasteControlConfiguration new];
        look.displayMode = UIPasteControlDisplayModeIconAndLabel;
        look.baseBackgroundColor = UIColor.secondarySystemFillColor;
        look.baseForegroundColor = UIColor.labelColor;
        UIPasteControl *paste = [[UIPasteControl alloc] initWithConfiguration:look];
        paste.target = t;
        UIToolbar *bar = [[UIToolbar alloc] initWithFrame:CGRectMake(0, 0, 320, 44)];
        bar.items = @[
            [[UIBarButtonItem alloc] initWithCustomView:paste],
            [[UIBarButtonItem alloc] initWithBarButtonSystemItem:UIBarButtonSystemItemFlexibleSpace target:nil action:nil],
            [[UIBarButtonItem alloc] initWithBarButtonSystemItem:UIBarButtonSystemItemDone target:t action:@selector(done)],
        ];
        [bar sizeToFit];
        t.inputAccessoryView = bar;
        [root addSubview:t];
    }
    [t restart];
    [t becomeFirstResponder];
}

// MARK: Pickers

- (void)documentPicker:(UIDocumentPickerViewController *)c didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls {
    NSMutableString *s = [NSMutableString stringWithString:self.exporting ? @"saved" : @"pick"];
    for (NSURL *u in urls) [s appendFormat:@"\n%@", addressOf(u)];
    send(s);
}

- (void)documentPickerWasCancelled:(UIDocumentPickerViewController *)c {
    send(@"cancel");
}

// MARK: The document scanner

- (void)documentCameraViewController:(VNDocumentCameraViewController *)c didFinishWithScan:(VNDocumentCameraScan *)scan {
    [c dismissViewControllerAnimated:YES completion:nil];
    // (Writing the pages takes a moment each: beside the app.)
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        NSMutableString *s = [NSMutableString stringWithString:@"photo"];
        for (NSUInteger i = 0; i < scan.pageCount; i++) {
            @autoreleasepool {
                NSString *path = [NSTemporaryDirectory() stringByAppendingPathComponent:[NSUUID.UUID.UUIDString stringByAppendingString:@".jpg"]];
                if ([UIImageJPEGRepresentation([scan imageOfPageAtIndex:i], 0.85) writeToFile:path atomically:YES]) [s appendFormat:@"\n%@", path];
            }
        }
        dispatch_async(dispatch_get_main_queue(), ^{
            send(s);
        });
    });
}

- (void)documentCameraViewControllerDidCancel:(VNDocumentCameraViewController *)c {
    [c dismissViewControllerAnimated:YES completion:nil];
    send(@"cancel");
}

- (void)documentCameraViewController:(VNDocumentCameraViewController *)c didFailWithError:(NSError *)error {
    [c dismissViewControllerAnimated:YES completion:nil];
    send(@"nocamera");
}

// MARK: The voice

- (void)speechSynthesizer:(AVSpeechSynthesizer *)s didStartSpeechUtterance:(AVSpeechUtterance *)u {
    send(@"speaking");
}

- (void)speechSynthesizer:(AVSpeechSynthesizer *)s didFinishSpeechUtterance:(AVSpeechUtterance *)u {
    if (!s.isSpeaking) quiet();
    glyphbind_wake();
}
@end

// MARK: What Rust calls

/// Before the app starts.
void gb_start(void) {
    events = [NSMutableArray new];
    glue = [GBGlue new];
    NSNotificationCenter *c = NSNotificationCenter.defaultCenter;
    [c addObserver:glue selector:@selector(launched:) name:UIApplicationDidFinishLaunchingNotification object:nil];
    [c addObserver:glue selector:@selector(away:) name:UIApplicationWillResignActiveNotification object:nil];
    [c addObserver:glue selector:@selector(back:) name:UIApplicationDidBecomeActiveNotification object:nil];
    [c addObserver:glue selector:@selector(keyboardMoved:) name:UIKeyboardWillChangeFrameNotification object:nil];
}

void gb_free(char *s) {
    free(s);
}

/// The next event (to be freed with gb_free), or NULL.
char *gb_poll(void) {
    NSString *e = events.firstObject;
    if (!e) return NULL;
    [events removeObjectAtIndex:0];
    return strdup(e.UTF8String ?: "");
}

/// What the notch, the home indicator and the keyboard cover: left, top, right, bottom, in pixels.
bool gb_insets(double out[4]) {
    UIWindow *w = mainWindow();
    if (!w) return false;
    UIEdgeInsets i = w.safeAreaInsets;
    double bottom = i.bottom, height = w.bounds.size.height;
    CGRect k = [w convertRect:glue.keyboard fromCoordinateSpace:w.screen.coordinateSpace];
    // (A keyboard floating over an iPad covers no edge.)
    if (!CGRectIsEmpty(k) && CGRectGetMaxY(k) >= height - 1) bottom = MAX(bottom, height - CGRectGetMinY(k));
    double s = w.screen.scale;
    out[0] = i.left * s;
    out[1] = i.top * s;
    out[2] = i.right * s;
    out[3] = bottom * s;
    return true;
}

static bool present(UIViewController *c) {
    UIViewController *top = topScreen();
    if (!top) return false;
    // iPad: a sheet that comes out of a point needs one (the top right corner, under the menus).
    c.popoverPresentationController.sourceView = top.view;
    c.popoverPresentationController.sourceRect = CGRectMake(top.view.bounds.size.width - 40, 60, 1, 1);
    [top presentViewController:c animated:YES completion:nil];
    return true;
}

/// Shows the document picker for files with these extensions (separated by spaces; none: any).
bool gb_pick(const char *extensions, bool multiple) {
    NSMutableArray<UTType *> *types = [NSMutableArray new];
    for (NSString *e in [@(extensions) componentsSeparatedByString:@" "]) {
        UTType *t = e.length ? [UTType typeWithFilenameExtension:e] : nil;
        if (t) [types addObject:t];
    }
    if (!types.count) [types addObject:UTTypeItem];
    UIDocumentPickerViewController *p = [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:types asCopy:NO];
    p.allowsMultipleSelection = multiple;
    p.delegate = glue;
    glue.exporting = NO;
    return present(p);
}

/// Asks where finished files go (paths, one per line).
bool gb_export(const char *paths) {
    NSMutableArray<NSURL *> *urls = [NSMutableArray new];
    for (NSString *p in [@(paths) componentsSeparatedByString:@"\n"]) {
        if (p.length) [urls addObject:[NSURL fileURLWithPath:p]];
    }
    if (!urls.count) return false;
    UIDocumentPickerViewController *p = [[UIDocumentPickerViewController alloc] initForExportingURLs:urls asCopy:YES];
    p.delegate = glue;
    glue.exporting = YES;
    return present(p);
}

/// Copies the document into the folder dir under its own name; its path there, or NULL.
char *gb_copy_in(const char *address, const char *dir) {
    NSURL *url = urlOf(address);
    if (!url) return NULL;
    BOOL open = [url startAccessingSecurityScopedResource];
    NSURL *to = [[NSURL fileURLWithPath:@(dir) isDirectory:YES] URLByAppendingPathComponent:url.lastPathComponent];
    __block BOOL ok = NO;
    // Coordinated: a document that is still in iCloud is fetched first. The copy the app has
    // goes only once the new one is there.
    NSURL *fresh = [to URLByAppendingPathExtension:@"new"];
    NSFileManager *files = NSFileManager.defaultManager;
    [[NSFileCoordinator new] coordinateReadingItemAtURL:url options:0 error:nil byAccessor:^(NSURL *from) {
        [files removeItemAtURL:fresh error:nil];
        if (![files copyItemAtURL:from toURL:fresh error:nil]) return;
        [files removeItemAtURL:to error:nil];
        ok = [files moveItemAtURL:fresh toURL:to error:nil];
    }];
    if (open) [url stopAccessingSecurityScopedResource];
    return ok ? strdup(to.path.UTF8String) : NULL;
}

/// Writes the file at path to the document, replacing its contents.
bool gb_copy_out(const char *path, const char *address) {
    NSURL *url = urlOf(address);
    NSData *data = [NSData dataWithContentsOfFile:@(path)];
    if (!url || !data) return false;
    // (Finished also when another app comes to the front meanwhile.)
    __block UIBackgroundTaskIdentifier task = [UIApplication.sharedApplication beginBackgroundTaskWithExpirationHandler:^{
        [UIApplication.sharedApplication endBackgroundTask:task];
        task = UIBackgroundTaskInvalid;
    }];
    BOOL open = [url startAccessingSecurityScopedResource];
    __block BOOL ok = NO;
    [[NSFileCoordinator new] coordinateWritingItemAtURL:url options:NSFileCoordinatorWritingForReplacing error:nil byAccessor:^(NSURL *to) {
        ok = [data writeToURL:to options:0 error:nil];
    }];
    if (open) [url stopAccessingSecurityScopedResource];
    if (task != UIBackgroundTaskInvalid) [UIApplication.sharedApplication endBackgroundTask:task];
    return ok;
}

/// Opens a web, DOI or e-mail address in the app the system chooses.
bool gb_open_url(const char *address) {
    NSURL *url = [NSURL URLWithString:@(address)];
    if (!url || !UIApplication.sharedApplication) return false;
    [UIApplication.sharedApplication openURL:url options:@{} completionHandler:nil];
    return true;
}

bool gb_print(const char *path, const char *title) {
    NSURL *url = [NSURL fileURLWithPath:@(path)];
    if (![UIPrintInteractionController canPrintURL:url]) return false;
    UIPrintInteractionController *c = UIPrintInteractionController.sharedPrintController;
    UIPrintInfo *info = [UIPrintInfo printInfo];
    info.jobName = @(title);
    info.outputType = UIPrintInfoOutputGeneral;
    c.printInfo = info;
    c.printingItem = url;
    UIView *v = topScreen().view;
    if (UIDevice.currentDevice.userInterfaceIdiom == UIUserInterfaceIdiomPad) {
        return [c presentFromRect:CGRectMake(v.bounds.size.width - 40, 60, 1, 1) inView:v animated:YES completionHandler:nil];
    }
    return [c presentAnimated:YES completionHandler:nil];
}

/// The share sheet: Mail, Messages, AirDrop, other apps.
bool gb_share(const char *path) {
    return present([[UIActivityViewController alloc] initWithActivityItems:@[ [NSURL fileURLWithPath:@(path)] ] applicationActivities:nil]);
}

/// The system's document scanner: finds the sheets, straightens them, several in a row.
bool gb_photo(void) {
    if (!VNDocumentCameraViewController.isSupported) {
        send(@"nocamera");
        return true;
    }
    VNDocumentCameraViewController *c = [VNDocumentCameraViewController new];
    c.delegate = glue;
    return present(c);
}

void gb_buzz(void) {
    [[[UIImpactFeedbackGenerator alloc] initWithStyle:UIImpactFeedbackStyleLight] impactOccurred];
}

void gb_copy_text(const char *text) {
    UIPasteboard.generalPasteboard.string = @(text);
}

void gb_keyboard(bool show) {
    if (show) {
        [glue type];
    } else {
        [glue.typing resignFirstResponder];
        [glue listen];
    }
}

/// The keyboard, the pickers and the clock at the top follow the app's own light or dark theme.
void gb_dark(bool dark) {
    mainWindow().overrideUserInterfaceStyle = dark ? UIUserInterfaceStyleDark : UIUserInterfaceStyleLight;
}

bool gb_speak(const char *text) {
    if (!glue.voice) {
        glue.voice = [AVSpeechSynthesizer new];
        glue.voice.delegate = glue;
    }
    // Heard with the ring switch on silent too, like any audio book.
    [AVAudioSession.sharedInstance setCategory:AVAudioSessionCategoryPlayback mode:AVAudioSessionModeSpokenAudio options:AVAudioSessionCategoryOptionDuckOthers error:nil];
    [glue.voice stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
    [glue.voice speakUtterance:[AVSpeechUtterance speechUtteranceWithString:@(text)]];
    return true;
}

void gb_stop_speaking(void) {
    [glue.voice stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
    quiet();
}

bool gb_speaking(void) {
    return glue.voice.isSpeaking;
}
