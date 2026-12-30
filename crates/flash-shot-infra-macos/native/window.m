//! ScreenCaptureKit 单窗口桥接。只向调用方返回目标窗口像素。
#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <dispatch/dispatch.h>
#include <math.h>
#include <stdint.h>
#include <unistd.h>

typedef struct {
    uint32_t window_id, owner_pid;
    double x, y, width, height;
} FSWindowTarget;

enum { FW_OK = 0, FW_PERMISSION = 1, FW_UNSUPPORTED = 2,
       FW_RETRY = 3, FW_INVALID = 4, FW_NOT_FOUND = 5 };

extern int fs_macos_rasterize(CGImageRef image, uint32_t width, uint32_t height, void *pixels);

// 回调只持有此对象，超时后不会访问调用方的输出地址。
@interface FSWindowResult : NSObject
@property(nonatomic, strong) NSData *pixels;
@property(nonatomic) uint32_t width;
@property(nonatomic) uint32_t height;
@property(nonatomic) int status;
@end
@implementation FSWindowResult
@end

// 区分用户拒绝、系统不支持、目标消失和可重试的系统错误。
static API_AVAILABLE(macos(14.2)) int fs_window_error(NSError *error, BOOL own) {
    if (!own && !CGPreflightScreenCaptureAccess()) return FW_PERMISSION;
    if (![error.domain isEqualToString:SCStreamErrorDomain]) return FW_RETRY;
    switch (error.code) {
        case SCStreamErrorUserDeclined: return FW_PERMISSION;
        case SCStreamErrorMissingEntitlements: return FW_UNSUPPORTED;
        case SCStreamErrorNoCaptureSource: return FW_NOT_FOUND;
#if defined(__MAC_27_0)
        case SCStreamErrorNotSupported: return FW_UNSUPPORTED;
#endif
        default: return FW_RETRY;
    }
}

static API_AVAILABLE(macos(14.2)) BOOL fs_window_matches(SCWindow *window, FSWindowTarget target) {
    CGRect frame = window.frame;
    return window.windowID == target.window_id &&
        (uint32_t)window.owningApplication.processID == target.owner_pid && window.isOnScreen &&
        fabs(frame.origin.x - target.x) <= 0.5 && fabs(frame.origin.y - target.y) <= 0.5 &&
        fabs(frame.size.width - target.width) <= 0.5 &&
        fabs(frame.size.height - target.height) <= 0.5;
}

static API_AVAILABLE(macos(14.2)) SCWindow *fs_find_window(SCShareableContent *content, FSWindowTarget target) {
    for (SCWindow *window in content.windows) {
        if (window.windowID == target.window_id)
            return fs_window_matches(window, target) ? window : nil;
    }
    return nil;
}

// 本进程目标只使用系统提供的当前进程列表，不请求屏幕录制权限。
static API_AVAILABLE(macos(14.2)) void fs_window_content(BOOL own, void (^completion)(SCShareableContent *, NSError *)) {
    if (own) {
        if (@available(macOS 14.4, *)) {
            [SCShareableContent getCurrentProcessShareableContentWithCompletionHandler:completion];
        } else {
            completion(nil, [NSError errorWithDomain:@"FlashShotWindow" code:FW_UNSUPPORTED userInfo:nil]);
        }
    } else {
        [SCShareableContent getShareableContentExcludingDesktopWindows:YES onScreenWindowsOnly:YES
            completionHandler:completion];
    }
}

static API_AVAILABLE(macos(14.2)) BOOL fs_window_dimensions(SCContentFilter *filter, FSWindowTarget target,
                                 uint32_t *width, uint32_t *height) {
    CGRect content = filter.contentRect;
    double scale = filter.pointPixelScale;
    double w = content.size.width * scale, h = content.size.height * scale;
    if (!isfinite(scale) || scale <= 0 || !isfinite(w) || !isfinite(h) ||
        w < 1 || h < 1 || w > INT32_MAX || h > INT32_MAX ||
        fabs(content.size.width - target.width) > 0.5 ||
        fabs(content.size.height - target.height) > 0.5) return NO;
    uint64_t pixel_width = (uint64_t)llround(w), pixel_height = (uint64_t)llround(h);
    if (!pixel_width || !pixel_height || pixel_width > 67108864 / pixel_height) return NO;
    *width = (uint32_t)pixel_width;
    *height = (uint32_t)pixel_height;
    return YES;
}

// 捕获后再次确认身份和位置。只有确认成功的像素才能交给调用方。
static API_AVAILABLE(macos(14.2)) void fs_window_confirm(BOOL own, FSWindowTarget target, FSWindowResult *result,
                              dispatch_semaphore_t done) {
    if (!own && !CGPreflightScreenCaptureAccess()) {
        result.status = FW_PERMISSION;
        dispatch_semaphore_signal(done);
        return;
    }
    fs_window_content(own, ^(SCShareableContent *content, NSError *error) {
        if (!own && !CGPreflightScreenCaptureAccess()) result.status = FW_PERMISSION;
        else if (error || !content) result.status = fs_window_error(error, own);
        else if (!fs_find_window(content, target)) result.status = FW_NOT_FOUND;
        else result.status = FW_OK;
        dispatch_semaphore_signal(done);
    });
}

static API_AVAILABLE(macos(14.2)) void fs_window_take(SCWindow *window, BOOL own, FSWindowTarget target, BOOL cursor,
                           FSWindowResult *result, dispatch_semaphore_t done) {
    SCContentFilter *filter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:window];
    uint32_t width = 0, height = 0;
    if (!filter || !fs_window_dimensions(filter, target, &width, &height)) {
        result.status = FW_UNSUPPORTED;
        dispatch_semaphore_signal(done);
        return;
    }
    SCStreamConfiguration *config = [SCStreamConfiguration new];
    config.width = width;
    config.height = height;
    config.showsCursor = cursor;
    config.ignoreShadowsSingleWindow = YES;
    config.captureResolution = SCCaptureResolutionBest;
    if (@available(macOS 14.2, *)) config.includeChildWindows = NO;
    [SCScreenshotManager captureImageWithFilter:filter configuration:config
        completionHandler:^(CGImageRef image, NSError *error) {
        if (error || !image) {
            result.status = fs_window_error(error, own);
            dispatch_semaphore_signal(done);
            return;
        }
        NSMutableData *pixels = [NSMutableData dataWithLength:(size_t)width * height * 4];
        int raster = fs_macos_rasterize(image, width, height, pixels.mutableBytes);
        if (raster != FW_OK) {
            result.status = raster;
            dispatch_semaphore_signal(done);
            return;
        }
        result.pixels = pixels;
        result.width = width;
        result.height = height;
        fs_window_confirm(own, target, result, done);
    }];
}

// 成功时返回拥有的 CFData。超时后所有异步对象仍由回调持有。
int fs_macos_window_capture(FSWindowTarget target, bool cursor, const void **data,
                            uint32_t *width, uint32_t *height) {
    if (!data || !width || !height) return FW_INVALID;
    *data = NULL;
    if (@available(macOS 14.2, *)) {
        BOOL own = target.owner_pid == (uint32_t)getpid();
        if (own) {
            if (@available(macOS 14.4, *)) { } else return FW_UNSUPPORTED;
        } else if (!CGPreflightScreenCaptureAccess()) {
            if (!CGRequestScreenCaptureAccess() || !CGPreflightScreenCaptureAccess())
                return FW_PERMISSION;
        }
        @autoreleasepool {
            FSWindowResult *result = [FSWindowResult new];
            result.status = FW_RETRY;
            dispatch_semaphore_t done = dispatch_semaphore_create(0);
            fs_window_content(own, ^(SCShareableContent *content, NSError *error) {
                if (error || !content) {
                    result.status = fs_window_error(error, own);
                    dispatch_semaphore_signal(done);
                    return;
                }
                SCWindow *window = fs_find_window(content, target);
                if (!window) {
                    result.status = FW_NOT_FOUND;
                    dispatch_semaphore_signal(done);
                    return;
                }
                fs_window_take(window, own, target, cursor, result, done);
            });
            if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 15 * NSEC_PER_SEC)) != 0)
                return FW_RETRY;
            if (result.status != FW_OK) return result.status;
            if (!result.pixels) return FW_INVALID;
            *data = (const void *)CFBridgingRetain(result.pixels);
            *width = result.width;
            *height = result.height;
            return FW_OK;
        }
    }
    return FW_UNSUPPORTED;
}
