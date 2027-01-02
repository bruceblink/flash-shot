//! ScreenCaptureKit 显示器截图桥接。调用方在后台线程等待结果。
#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <dispatch/dispatch.h>
#include <stdint.h>
#include <string.h>

typedef struct {
    uint32_t display_id;
    uint32_t width;
    uint32_t height;
    uint32_t primary;
    double points_x;
    double points_y;
    double points_width;
    double points_height;
} FSDisplay;

enum { FS_OK = 0, FS_PERMISSION = 1, FS_UNSUPPORTED = 2, FS_RETRY = 3, FS_INVALID = 4, FS_ENTITLEMENT = 5, FS_STOPPED = 6 };

// 超时后回调仍可能到达。结果由 Objective-C 对象持有，不引用调用方的缓冲区。
@interface FSCaptureResult : NSObject
@property(nonatomic, strong) NSData *pixels;
@property(nonatomic) int status;
@property(atomic) BOOL expired;
@end
@implementation FSCaptureResult
@end

// 返回活动显示器的全局点坐标和原生像素尺寸。布局变化时要求调用方重试。
int fs_macos_displays(FSDisplay *out, uint32_t capacity, uint32_t *written) {
    if (!out || !written || !capacity || capacity > 64) return FS_INVALID;
    uint32_t count = 0;
    CGDirectDisplayID displays[64];
    if (CGGetActiveDisplayList(0, NULL, &count) != kCGErrorSuccess) return FS_RETRY;
    if (!count || count > capacity) return FS_UNSUPPORTED;
    if (CGGetActiveDisplayList(capacity, displays, &count) != kCGErrorSuccess ||
        !count || count > capacity) return FS_RETRY;
    for (uint32_t i = 0; i < count; i++) {
        CGDirectDisplayID display = displays[i];
        if (CGDisplayRotation(display) != 0 || CGDisplayIsInMirrorSet(display)) return FS_UNSUPPORTED;
        CGRect bounds = CGDisplayBounds(display);
        CGDisplayModeRef mode = CGDisplayCopyDisplayMode(display);
        if (!mode) return FS_RETRY;
        size_t width = CGDisplayModeGetPixelWidth(mode), height = CGDisplayModeGetPixelHeight(mode);
        CGDisplayModeRelease(mode);
        if (bounds.size.width <= 0 || bounds.size.height <= 0 || width == 0 || height == 0 ||
            width > INT32_MAX || height > INT32_MAX) return FS_UNSUPPORTED;
        out[i] = (FSDisplay){ display, (uint32_t)width, (uint32_t)height,
            display == CGMainDisplayID(), bounds.origin.x, bounds.origin.y,
            bounds.size.width, bounds.size.height };
    }
    uint32_t current_count = 0;
    if (CGGetActiveDisplayList(0, NULL, &current_count) != kCGErrorSuccess || current_count != count)
        return FS_RETRY;
    *written = count;
    return FS_OK;
}

// 光标使用 Core Graphics 全局点坐标，与显示器布局使用相同的左上原点。
int fs_macos_cursor_position(double *x, double *y) {
    if (!x || !y) return FS_INVALID;
    CGEventRef event = CGEventCreate(NULL);
    if (!event) return FS_RETRY;
    CGPoint location = CGEventGetLocation(event);
    CFRelease(event);
    *x = location.x;
    *y = location.y;
    return FS_OK;
}

int fs_macos_move_cursor(double x, double y) {
    return CGWarpMouseCursorPosition(CGPointMake(x, y)) == kCGErrorSuccess ? FS_OK : FS_RETRY;
}

// 将系统图像写成从左上角开始的紧密 BGRA8 行，使用 sRGB 色彩空间。
int fs_macos_rasterize(CGImageRef image, uint32_t width, uint32_t height, void *pixels) {
    if (!image || !pixels || CGImageGetWidth(image) != width || CGImageGetHeight(image) != height)
        return FS_INVALID;
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    if (!space) return FS_RETRY;
    CGContextRef context = CGBitmapContextCreate(pixels, width, height, 8, (size_t)width * 4,
        space, kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst);
    CGColorSpaceRelease(space);
    if (!context) return FS_RETRY;
    CGContextDrawImage(context, CGRectMake(0, 0, width, height), image);
    CGContextRelease(context);
    return FS_OK;
}

// 使用已知的两行像素检查系统图像转换，不访问屏幕。
int fs_macos_test_raster(void *pixels) {
    const uint8_t source[] = { 3, 2, 1, 255, 6, 5, 4, 255, 99, 99, 99, 99,
                               9, 8, 7, 255, 64, 32, 16, 128, 99, 99, 99, 99 };
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    if (!space) return FS_RETRY;
    CGDataProviderRef provider = CGDataProviderCreateWithData(NULL, source, sizeof(source), NULL);
    CGImageRef image = CGImageCreate(2, 2, 8, 32, 12, space,
        kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst, provider, NULL, false,
        kCGRenderingIntentDefault);
    int result = fs_macos_rasterize(image, 2, 2, pixels);
    if (image) CGImageRelease(image);
    if (provider) CGDataProviderRelease(provider);
    CGColorSpaceRelease(space);
    return result;
}

static int deliver_frame(FSCaptureResult *result, size_t length, void *pixels, bool allowed) {
    if (result.status != FS_OK) return result.status;
    // 异步等待期间授权可能撤销。复制前只检查，不再次请求权限。
    if (!allowed) return FS_PERMISSION;
    if (result.pixels.length != length) return FS_INVALID;
    memcpy(pixels, result.pixels.bytes, length);
    return FS_OK;
}

// 仅使用一个固定的合成像素，不查询权限、不访问屏幕。
int fs_macos_test_delivery(bool allowed, void *pixels) {
    @autoreleasepool {
        const uint8_t sample[] = {3, 2, 1, 255};
        FSCaptureResult *result = [FSCaptureResult new];
        result.status = FS_OK;
        result.pixels = [NSData dataWithBytes:sample length:sizeof(sample)];
        return deliver_frame(result, sizeof(sample), pixels, allowed);
    }
}

static API_AVAILABLE(macos(14.0)) int display_error(NSError *error, bool allowed) {
    if (!allowed) return FS_PERMISSION;
    if (![error.domain isEqualToString:SCStreamErrorDomain]) return FS_RETRY;
    switch (error.code) {
        case SCStreamErrorUserStopped: return FS_STOPPED;
        case SCStreamErrorUserDeclined: return FS_PERMISSION;
        case SCStreamErrorMissingEntitlements: return FS_ENTITLEMENT;
        default: return FS_RETRY;
    }
}

static API_AVAILABLE(macos(14.0)) int display_list_status(NSError *error, bool present, bool allowed) {
    return (!allowed || error || !present) ? display_error(error, allowed) : FS_OK;
}

static bool can_continue(FSCaptureResult *result) {
    return !result.expired;
}

// 只阻止后续阶段，不声称能取消已提交的系统请求。
static bool wait_for_frame(FSCaptureResult *result, dispatch_semaphore_t done, dispatch_time_t until) {
    if (dispatch_semaphore_wait(done, until) == 0) return true;
    result.expired = YES;
    return false;
}

int fs_macos_test_late_callback(bool expired) {
    @autoreleasepool {
        FSCaptureResult *result = [FSCaptureResult new];
        result.status = FS_RETRY;
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        if (!expired) dispatch_semaphore_signal(done);
        wait_for_frame(result, done, DISPATCH_TIME_NOW);
        return can_continue(result) ? FS_OK : FS_RETRY;
    }
}

// 仅模拟显示列表返回时的状态，不枚举真实显示设备。
int fs_macos_test_display_list(bool present, bool allowed) {
    if (@available(macOS 14.0, *)) return display_list_status(nil, present, allowed);
    return FS_UNSUPPORTED;
}

// 只创建合成错误，不访问桌面，也不查询系统授权。
int fs_macos_test_display_error(int code, bool stream, bool allowed) {
    if (@available(macOS 14.0, *)) {
        @autoreleasepool {
            NSError *error = [NSError errorWithDomain:(stream ? SCStreamErrorDomain : NSCocoaErrorDomain)
                                                  code:code userInfo:nil];
            return display_error(error, allowed);
        }
    }
    return FS_UNSUPPORTED;
}

// 仅在用户发起截图时请求系统权限。授权后仍可能需要重新启动应用。
int fs_macos_capture(uint32_t display_id, uint32_t width, uint32_t height,
                     bool cursor, void *pixels) {
    if (@available(macOS 14.0, *)) {
        if (!CGPreflightScreenCaptureAccess() && !CGRequestScreenCaptureAccess()) return FS_PERMISSION;
        if (!CGPreflightScreenCaptureAccess()) return FS_PERMISSION;
        if (!pixels || !width || !height || (uint64_t)width * height > 67108864) return FS_INVALID;
        @autoreleasepool {
            FSCaptureResult *result = [FSCaptureResult new];
            result.status = FS_RETRY;
            dispatch_semaphore_t done = dispatch_semaphore_create(0);
            [SCShareableContent getShareableContentExcludingDesktopWindows:NO onScreenWindowsOnly:YES
                completionHandler:^(SCShareableContent *content, NSError *error) {
                if (!can_continue(result)) return;
                int list_status = display_list_status(error, content != nil, CGPreflightScreenCaptureAccess());
                if (list_status != FS_OK) {
                    result.status = list_status;
                    dispatch_semaphore_signal(done); return;
                }
                SCDisplay *selected = nil;
                for (SCDisplay *display in content.displays) {
                    if (display.displayID == display_id) { selected = display; break; }
                }
                if (!selected) { dispatch_semaphore_signal(done); return; }
                SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:selected excludingWindows:@[]];
                // 使用过滤器的点到像素比例核对显示模式，避免产生缩放后的帧。
                if (llround(filter.contentRect.size.width * filter.pointPixelScale) != width ||
                    llround(filter.contentRect.size.height * filter.pointPixelScale) != height) {
                    result.status = FS_UNSUPPORTED;
                    dispatch_semaphore_signal(done); return;
                }
                SCStreamConfiguration *config = [SCStreamConfiguration new];
                config.width = width;
                config.height = height;
                config.showsCursor = cursor;
                if (!can_continue(result)) return;
                [SCScreenshotManager captureImageWithFilter:filter configuration:config
                    completionHandler:^(CGImageRef image, NSError *capture_error) {
                    if (!can_continue(result)) return;
                    if (capture_error || !image) {
                        result.status = display_error(capture_error, CGPreflightScreenCaptureAccess());
                    } else {
                        NSMutableData *data = [NSMutableData dataWithLength:(size_t)width * height * 4];
                        result.status = fs_macos_rasterize(image, width, height, data.mutableBytes);
                        if (result.status == FS_OK) result.pixels = data;
                    }
                    dispatch_semaphore_signal(done);
                }];
            }];
            if (!wait_for_frame(result, done, dispatch_time(DISPATCH_TIME_NOW, 15 * NSEC_PER_SEC)))
                return FS_RETRY;
            return deliver_frame(result, (size_t)width * height * 4, pixels,
                                 CGPreflightScreenCaptureAccess());
        }
    }
    return FS_UNSUPPORTED;
}
