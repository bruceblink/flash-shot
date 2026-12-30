//! 仅为显式启动的单窗口验收创建非激活小窗口。
#import <AppKit/AppKit.h>
#import <CoreFoundation/CoreFoundation.h>
#import <dispatch/dispatch.h>
#include <stdint.h>
#include <unistd.h>

typedef struct {
    uint32_t window_id, owner_pid;
    double x, y, width, height, scale;
} FSWindowAcceptanceTarget;

typedef int (*FSWindowAcceptanceCallback)(FSWindowAcceptanceTarget);
static const uint32_t fs_test_colors[16] = {
    0xff0000, 0xff8000, 0x80ff00, 0x00ff00,
    0xff00ff, 0xffffff, 0x808080, 0x00ffff,
    0x8000ff, 0x202020, 0xc0c0c0, 0x0080ff,
    0x0000ff, 0x004080, 0x808000, 0xffff00
};

@interface FSWindowAcceptancePanel : NSPanel
@end
@implementation FSWindowAcceptancePanel
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

@interface FSWindowAcceptanceColorView : NSView
@end
@implementation FSWindowAcceptanceColorView
- (BOOL)isFlipped { return YES; }
- (BOOL)isOpaque { return YES; }
- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    NSSize size = self.bounds.size;
    for (int i = 0; i < 16; i++) {
        uint32_t c = fs_test_colors[i];
        [[NSColor colorWithSRGBRed:((c >> 16) & 255) / 255.0
                            green:((c >> 8) & 255) / 255.0
                             blue:(c & 255) / 255.0 alpha:1] setFill];
        NSRectFill(NSMakeRect((i % 4) * size.width / 4, (i / 4) * size.height / 4,
                              size.width / 4, size.height / 4));
    }
}
@end

// 只传递本进程窗口的身份与几何。主线程持有窗口，六秒后关闭。
int fs_macos_window_acceptance_run(FSWindowAcceptanceCallback callback) {
    @autoreleasepool {
        if (![NSThread isMainThread] || !callback) return 1;
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        NSScreen *primary = NSScreen.screens.firstObject;
        if (!primary || primary.frame.size.width < 300 || primary.frame.size.height < 220)
            return 1;
        NSRect rect = NSMakeRect(NSMinX(primary.frame) + 32, NSMinY(primary.frame) + 32, 240, 160);
        FSWindowAcceptancePanel *panel = [[FSWindowAcceptancePanel alloc] initWithContentRect:rect
            styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
            backing:NSBackingStoreBuffered defer:NO screen:primary];
        if (!panel) return 1;
        panel.releasedWhenClosed = NO;
        panel.ignoresMouseEvents = YES;
        panel.hidesOnDeactivate = NO;
        panel.level = NSNormalWindowLevel;
        panel.opaque = YES;
        panel.hasShadow = NO;
        panel.contentView = [[FSWindowAcceptanceColorView alloc] initWithFrame:NSMakeRect(0, 0, 240, 160)];
        [panel orderBack:nil];
        [panel displayIfNeeded];
        NSRect actual = [panel convertRectToScreen:panel.contentView.bounds];
        NSInteger number = panel.windowNumber;
        if (number <= 0) { [panel close]; return 1; }
        FSWindowAcceptanceTarget target = {
            (uint32_t)number, (uint32_t)getpid(), NSMinX(actual),
            NSMaxY(primary.frame) - NSMaxY(actual), NSWidth(actual), NSHeight(actual),
            panel.backingScaleFactor
        };
        __block int result = 2;
        __block BOOL done = NO;
        CFRunLoopRef loop = CFRunLoopGetCurrent();
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 400 * NSEC_PER_MSEC),
                       dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            int status = callback(target);
            dispatch_async(dispatch_get_main_queue(), ^{
                if (!done) { result = status; done = YES; [panel close]; CFRunLoopStop(loop); }
            });
        });
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 6 * NSEC_PER_SEC),
                       dispatch_get_main_queue(), ^{
            if (!done) { done = YES; [panel close]; CFRunLoopStop(loop); }
        });
        CFRunLoopRun();
        return result;
    }
}
