//! 使用 Apple Vision 在本机识别 PNG 文字。调用方限制进程运行时间。
#import <Foundation/Foundation.h>
#import <ImageIO/ImageIO.h>
#import <Vision/Vision.h>
#include <stdint.h>
#include <string.h>

enum { FV_OK = 0, FV_UNSUPPORTED = 1, FV_INVALID = 2, FV_LIMIT = 3, FV_FAILED = 4 };
static const uint64_t FV_MAX_PIXELS = 67108864;
static const uint64_t FV_MAX_FILE_BYTES = 268435456;
static const NSUInteger FV_MAX_TEXT_BYTES = 8 * 1024 * 1024;

static NSArray<NSString *> *fs_vision_languages(int language) {
    switch (language) {
        case 0: return @[@"en-US"];
        case 1: return @[@"zh-Hans"];
        case 2: return @[@"zh-Hans", @"en-US"];
        default: return nil;
    }
}

// 使用当前识别级别和系统修订版查询实际支持的语言。
static API_AVAILABLE(macos(12.0)) int fs_vision_configure(VNRecognizeTextRequest *request, int language) {
    NSArray<NSString *> *requested = fs_vision_languages(language);
    if (!requested) return -FV_INVALID;
    request.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
    NSError *error = nil;
    NSArray<NSString *> *supported = [request supportedRecognitionLanguagesAndReturnError:&error];
    if (!supported || error) return -FV_FAILED;
    for (NSString *item in requested) {
        if (![supported containsObject:item]) return 0;
    }
    request.recognitionLanguages = requested;
    return 1;
}

int fs_vision_supports(int language) {
    if (@available(macOS 12.0, *)) {
        @autoreleasepool {
            return fs_vision_configure([VNRecognizeTextRequest new], language);
        }
    }
    return -FV_UNSUPPORTED;
}

// 先检查 PNG 文件和尺寸，再让 ImageIO 解码，避免超出像素预算。
static int fs_vision_image(const char *path, CGImageRef *image) {
    if (!path || !image) return FV_INVALID;
    NSFileManager *manager = [NSFileManager defaultManager];
    NSString *name = [manager stringWithFileSystemRepresentation:path length:strlen(path)];
    if (!name) return FV_INVALID;
    NSDictionary<NSFileAttributeKey, id> *attributes = [manager attributesOfItemAtPath:name error:nil];
    if (!attributes || ![attributes[NSFileType] isEqual:NSFileTypeRegular]) return FV_INVALID;
    if ([attributes[NSFileSize] unsignedLongLongValue] > FV_MAX_FILE_BYTES) return FV_LIMIT;
    NSURL *url = [NSURL fileURLWithPath:name];
    CGImageSourceRef source = CGImageSourceCreateWithURL((__bridge CFURLRef)url, NULL);
    if (!source) return FV_INVALID;
    int status = FV_INVALID;
    CFStringRef type = CGImageSourceGetType(source);
    if (type && CFEqual(type, CFSTR("public.png")) && CGImageSourceGetCount(source) == 1) {
        NSDictionary *properties = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(source, 0, NULL));
        uint64_t width = [properties[(__bridge NSString *)kCGImagePropertyPixelWidth] unsignedLongLongValue];
        uint64_t height = [properties[(__bridge NSString *)kCGImagePropertyPixelHeight] unsignedLongLongValue];
        if (width && height) {
            if (width > FV_MAX_PIXELS / height) status = FV_LIMIT;
            else {
                *image = CGImageSourceCreateImageAtIndex(source, 0, NULL);
                if (*image) status = FV_OK;
            }
        }
    }
    CFRelease(source);
    return status;
}

// 每行只取最佳候选，限制 UTF-8 输出大小。空白图返回空文本。
static int fs_vision_text(NSArray<VNRecognizedTextObservation *> *observations, const void **data) {
    NSMutableString *text = [NSMutableString new];
    NSUInteger bytes = 0;
    for (VNRecognizedTextObservation *observation in observations) {
        NSString *line = [observation topCandidates:1].firstObject.string;
        if (!line.length) continue;
        NSUInteger length = [line lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
        NSUInteger separator = text.length ? 1 : 0;
        if (length > FV_MAX_TEXT_BYTES - bytes || separator > FV_MAX_TEXT_BYTES - bytes - length)
            return FV_LIMIT;
        if (separator) [text appendString:@"\n"];
        [text appendString:line];
        bytes += length + separator;
    }
    NSData *encoded = [text dataUsingEncoding:NSUTF8StringEncoding];
    if (!encoded || encoded.length != bytes) return FV_FAILED;
    *data = (const void *)CFBridgingRetain(encoded);
    return FV_OK;
}

// 成功时交付拥有的 CFData；失败时不交付数据或系统错误详情。
int fs_vision_recognize(const char *path, int language, const void **data) {
    if (!data) return FV_INVALID;
    *data = NULL;
    if (@available(macOS 12.0, *)) {
        @autoreleasepool {
            VNRecognizeTextRequest *request = [VNRecognizeTextRequest new];
            int support = fs_vision_configure(request, language);
            if (support != 1) return support == 0 ? FV_UNSUPPORTED : -support;
            CGImageRef image = NULL;
            int status = fs_vision_image(path, &image);
            if (status != FV_OK) return status;
            VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
            NSError *error = nil;
            BOOL success = [handler performRequests:@[request] error:&error];
            CGImageRelease(image);
            if (!success || error) return FV_FAILED;
            return fs_vision_text(request.results, data);
        }
    }
    return FV_UNSUPPORTED;
}
