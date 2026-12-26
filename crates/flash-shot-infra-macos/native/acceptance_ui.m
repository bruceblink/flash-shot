//! 隔离截图验收窗口。权限请求和截图均由用户点击按钮触发。
#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <dispatch/dispatch.h>

typedef int (*FSCaptureCallback)(void);
typedef void (*FSPermissionCallback)(bool, bool, bool);
typedef void (*FSStageCallback)(const char *);

@interface FSAcceptanceWindow : NSObject <NSApplicationDelegate, NSWindowDelegate>
@property(nonatomic, strong) NSWindow *window;
@property(nonatomic, strong) NSTextField *status;
@property(nonatomic, strong) NSButton *button;
@property(nonatomic) FSCaptureCallback capture;
@property(nonatomic) FSPermissionCallback permission;
@property(nonatomic) FSStageCallback stage;
@end

@implementation FSAcceptanceWindow
- (void)showStatus:(NSString *)message {
    self.status.stringValue = message;
}

- (void)captureClicked:(id)sender {
    (void)sender;
    self.button.enabled = NO;
    BOOL before = CGPreflightScreenCaptureAccess();
    BOOL requested = before ? YES : CGRequestScreenCaptureAccess();
    BOOL after = CGPreflightScreenCaptureAccess();
    self.permission(before, requested, after);
    NSLog(@"Flash Shot acceptance permission before=%d request=%d after=%d", before, requested, after);
    if (!after) {
        [self showStatus:[NSString stringWithFormat:
            @"Screen recording unavailable (preflight: %s, request: %s). Enable this app in System Settings, then retry or relaunch.",
            before ? "yes" : "no", requested ? "yes" : "no"]];
        self.button.enabled = YES;
        return;
    }
    [self showStatus:@"Permission available. Capturing after this window hides."];
    self.stage("capture_scheduled");
    [self.window orderOut:nil];
    // 让窗口隐藏先进入系统合成队列，再在后台调用真实截图实现。
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 500 * NSEC_PER_MSEC),
                   dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        self.stage("capture_started");
        int result = self.capture();
        dispatch_async(dispatch_get_main_queue(), ^{
            [self showStatus:result == 0 ? @"Capture saved. See the isolated output directory."
                                         : @"Capture failed. See the isolated diagnostic log."];
            self.button.enabled = YES;
            [NSApp activateIgnoringOtherApps:YES];
            [self.window makeKeyAndOrderFront:nil];
            self.stage("capture_ui_restored");
        });
    });
}

- (BOOL)applicationShouldTerminateAfterLastWindowClosed:(NSApplication *)sender {
    (void)sender;
    // 截图期间可以隐藏唯一窗口。用户主动关闭窗口时由委托退出。
    return NO;
}

- (void)windowWillClose:(NSNotification *)notification {
    (void)notification;
    self.stage("window_closed");
    [NSApp terminate:nil];
}

- (void)applicationWillTerminate:(NSNotification *)notification {
    (void)notification;
    self.stage("application_will_terminate");
}

- (void)applicationDidFinishLaunching:(NSNotification *)notification {
    (void)notification;
    self.window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 440, 170)
        styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable
        backing:NSBackingStoreBuffered defer:NO];
    self.window.title = @"Flash Shot Capture Acceptance";
    self.window.delegate = self;
    NSView *content = self.window.contentView;
    self.status = [NSTextField wrappingLabelWithString:@"Ready. Show the test grid, then click Capture."];
    self.status.frame = NSMakeRect(20, 65, 400, 80);
    [content addSubview:self.status];
    self.button = [NSButton buttonWithTitle:@"Capture test display" target:self action:@selector(captureClicked:)];
    self.button.frame = NSMakeRect(20, 20, 180, 32);
    [content addSubview:self.button];
    [self.window center];
    [self.window makeKeyAndOrderFront:nil];
    [NSApp activateIgnoringOtherApps:YES];
}
@end

// Rust 持有回调函数，直到 AppKit 事件循环退出。
int fs_acceptance_ui_run(FSCaptureCallback capture, FSPermissionCallback permission,
                         FSStageCallback stage) {
    @autoreleasepool {
        if (!capture || !permission || !stage || ![NSThread isMainThread]) return 1;
        NSProcessInfo *process = NSProcessInfo.processInfo;
        [process disableAutomaticTermination:@"Flash Shot capture acceptance"];
        [process disableSuddenTermination];
        NSApplication *app = [NSApplication sharedApplication];
        [app setActivationPolicy:NSApplicationActivationPolicyRegular];
        // NSApplication 的 delegate 不持有对象，运行循环结束前必须保留它。
        __attribute__((objc_precise_lifetime)) FSAcceptanceWindow *delegate = [FSAcceptanceWindow new];
        delegate.capture = capture;
        delegate.permission = permission;
        delegate.stage = stage;
        app.delegate = delegate;
        [app run];
        app.delegate = nil;
        [process enableSuddenTermination];
        [process enableAutomaticTermination:@"Flash Shot capture acceptance"];
        return 0;
    }
}
