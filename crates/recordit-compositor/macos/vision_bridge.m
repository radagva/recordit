#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreImage/CoreImage.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#import <ImageIO/ImageIO.h>
#import <Metal/Metal.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <Vision/Vision.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

// ---------------------------------------------------------------------------
// Apple Vision Person Segmentation + Metal CoreImage Blur / Background Swap
// ---------------------------------------------------------------------------

@interface RecorditVisionProcessor : NSObject
@property (nonatomic, strong) VNSequenceRequestHandler *seqHandler;
@property (nonatomic, strong) VNGeneratePersonSegmentationRequest *segRequest;
@property (nonatomic, strong) CIContext *ciContext;
@property (nonatomic, assign) CGColorSpaceRef colorSpace;
@property (nonatomic, strong) NSMutableData *maskScratch;
@end

@implementation RecorditVisionProcessor

- (instancetype)init {
    self = [super init];
    if (self) {
        _seqHandler = [[VNSequenceRequestHandler alloc] init];
        _segRequest = [[VNGeneratePersonSegmentationRequest alloc] init];
        _segRequest.qualityLevel = VNGeneratePersonSegmentationRequestQualityLevelBalanced;
        _segRequest.outputPixelFormat = kCVPixelFormatType_OneComponent8;

        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (device) {
            _ciContext = [CIContext contextWithMTLDevice:device
                                                 options:@{kCIContextUseSoftwareRenderer: @NO}];
        } else {
            _ciContext = [CIContext contextWithOptions:nil];
        }
        _colorSpace = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    }
    return self;
}

- (void)dealloc {
    if (_colorSpace) {
        CGColorSpaceRelease(_colorSpace);
        _colorSpace = NULL;
    }
}

- (CIImage *)ciImageFromTopDownRgba:(const uint8_t *)rgba width:(uint32_t)w height:(uint32_t)h {
    size_t rowBytes = (size_t)w * 4;
    NSData *data = [NSData dataWithBytesNoCopy:(void *)rgba length:rowBytes * h freeWhenDone:NO];
    CIImage *raw = [CIImage imageWithBitmapData:data
                                    bytesPerRow:rowBytes
                                           size:CGSizeMake(w, h)
                                         format:kCIFormatRGBA8
                                     colorSpace:self.colorSpace];
    // CoreImage bitmaps are bottom-up; flip vertically so Vision & CoreImage see upright pixels.
    CGAffineTransform flip = CGAffineTransformMake(1.0, 0.0, 0.0, -1.0, 0.0, (CGFloat)h);
    return [raw imageByApplyingTransform:flip];
}

- (void)renderUprightCiImage:(CIImage *)img toTopDownRgba:(uint8_t *)outRgba width:(uint32_t)w height:(uint32_t)h {
    CGAffineTransform flip = CGAffineTransformMake(1.0, 0.0, 0.0, -1.0, 0.0, (CGFloat)h);
    CIImage *flipped = [img imageByApplyingTransform:flip];
    [self.ciContext render:flipped
                  toBitmap:outRgba
                  rowBytes:(size_t)w * 4
                    bounds:CGRectMake(0, 0, w, h)
                    format:kCIFormatRGBA8
                colorSpace:self.colorSpace];
}

- (CIImage *)personMaskForImage:(CIImage *)upright width:(uint32_t)w height:(uint32_t)h {
    NSError *err = nil;
    BOOL ok = [self.seqHandler performRequests:@[self.segRequest] onCIImage:upright error:&err];
    if (!ok || err) {
        return nil;
    }
    VNPixelBufferObservation *obs = self.segRequest.results.firstObject;
    if (!obs || !obs.pixelBuffer) {
        return nil;
    }
    CIImage *mask = [CIImage imageWithCVPixelBuffer:obs.pixelBuffer];
    CGFloat mw = mask.extent.size.width;
    CGFloat mh = mask.extent.size.height;
    if (mw <= 0 || mh <= 0) return nil;
    CGAffineTransform scale = CGAffineTransformMakeScale((CGFloat)w / mw, (CGFloat)h / mh);
    CIImage *scaled = [mask imageByApplyingTransform:scale];
    // Slight feather softens hair/shoulder edges naturally.
    CIFilter *feather = [CIFilter filterWithName:@"CIGaussianBlur"];
    [feather setValue:[scaled imageByClampingToExtent] forKey:kCIInputImageKey];
    [feather setValue:@(1.2) forKey:kCIInputRadiusKey];
    return [feather.outputImage imageByCroppingToRect:CGRectMake(0, 0, w, h)];
}

@end

void *recordit_vision_create(void) {
    @autoreleasepool {
        RecorditVisionProcessor *proc = [[RecorditVisionProcessor alloc] init];
        return (__bridge_retained void *)proc;
    }
}

void recordit_vision_destroy(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        RecorditVisionProcessor *proc = (__bridge_transfer RecorditVisionProcessor *)handle;
        (void)proc;
    }
}

int32_t recordit_vision_blur_rgba(
    void *handle,
    const uint8_t *in_rgba,
    uint32_t width,
    uint32_t height,
    float blur_radius,
    uint8_t *out_rgba
) {
    if (!handle || !in_rgba || !out_rgba || width < 4 || height < 4) return -1;
    @autoreleasepool {
        RecorditVisionProcessor *proc = (__bridge RecorditVisionProcessor *)handle;
        CGRect extent = CGRectMake(0, 0, width, height);
        CIImage *src = [proc ciImageFromTopDownRgba:in_rgba width:width height:height];
        CIImage *mask = [proc personMaskForImage:src width:width height:height];
        if (!mask) {
            memcpy(out_rgba, in_rgba, (size_t)width * (size_t)height * 4);
            return 0;
        }

        CIFilter *blur = [CIFilter filterWithName:@"CIGaussianBlur"];
        [blur setValue:[src imageByClampingToExtent] forKey:kCIInputImageKey];
        [blur setValue:@(blur_radius) forKey:kCIInputRadiusKey];
        CIImage *blurredBg = [blur.outputImage imageByCroppingToRect:extent];

        CIFilter *blend = [CIFilter filterWithName:@"CIBlendWithMask"];
        [blend setValue:src forKey:kCIInputImageKey];
        [blend setValue:blurredBg forKey:kCIInputBackgroundImageKey];
        [blend setValue:mask forKey:kCIInputMaskImageKey];

        CIImage *result = [blend.outputImage imageByCroppingToRect:extent];
        [proc renderUprightCiImage:result toTopDownRgba:out_rgba width:width height:height];
        return 1;
    }
}

int32_t recordit_vision_replace_bg_rgba(
    void *handle,
    const uint8_t *cam_rgba,
    uint32_t cam_w,
    uint32_t cam_h,
    const uint8_t *bg_rgba,
    uint32_t bg_w,
    uint32_t bg_h,
    uint8_t *out_rgba
) {
    if (!handle || !cam_rgba || !bg_rgba || !out_rgba || cam_w < 4 || cam_h < 4 || bg_w < 1 || bg_h < 1) {
        return -1;
    }
    @autoreleasepool {
        RecorditVisionProcessor *proc = (__bridge RecorditVisionProcessor *)handle;
        CGRect extent = CGRectMake(0, 0, cam_w, cam_h);
        CIImage *src = [proc ciImageFromTopDownRgba:cam_rgba width:cam_w height:cam_h];
        CIImage *mask = [proc personMaskForImage:src width:cam_w height:cam_h];
        if (!mask) {
            memcpy(out_rgba, cam_rgba, (size_t)cam_w * (size_t)cam_h * 4);
            return 0;
        }

        CIImage *bgRaw = [proc ciImageFromTopDownRgba:bg_rgba width:bg_w height:bg_h];
        // Scale background to cover the camera frame preserving aspect ratio.
        CGFloat sx = (CGFloat)cam_w / (CGFloat)bg_w;
        CGFloat sy = (CGFloat)cam_h / (CGFloat)bg_h;
        CGFloat scale = sx > sy ? sx : sy;
        CGFloat scaledW = (CGFloat)bg_w * scale;
        CGFloat scaledH = (CGFloat)bg_h * scale;
        CGFloat tx = ((CGFloat)cam_w - scaledW) * 0.5;
        CGFloat ty = ((CGFloat)cam_h - scaledH) * 0.5;
        CGAffineTransform xform = CGAffineTransformConcat(
            CGAffineTransformMakeScale(scale, scale),
            CGAffineTransformMakeTranslation(tx, ty)
        );
        CIImage *bgCover = [[bgRaw imageByApplyingTransform:xform] imageByCroppingToRect:extent];

        CIFilter *blend = [CIFilter filterWithName:@"CIBlendWithMask"];
        [blend setValue:src forKey:kCIInputImageKey];
        [blend setValue:bgCover forKey:kCIInputBackgroundImageKey];
        [blend setValue:mask forKey:kCIInputMaskImageKey];

        CIImage *result = [blend.outputImage imageByCroppingToRect:extent];
        [proc renderUprightCiImage:result toTopDownRgba:out_rgba width:cam_w height:cam_h];
        return 1;
    }
}

int32_t recordit_vision_remove_bg_rgba(
    void *handle,
    const uint8_t *in_rgba,
    uint32_t width,
    uint32_t height,
    uint8_t *out_rgba
) {
    if (!handle || !in_rgba || !out_rgba || width < 4 || height < 4) return -1;
    @autoreleasepool {
        RecorditVisionProcessor *proc = (__bridge RecorditVisionProcessor *)handle;
        CIImage *src = [proc ciImageFromTopDownRgba:in_rgba width:width height:height];
        CIImage *mask = [proc personMaskForImage:src width:width height:height];
        if (!mask) {
            memcpy(out_rgba, in_rgba, (size_t)width * (size_t)height * 4);
            return 0;
        }

        size_t pxCount = (size_t)width * (size_t)height;
        if (!proc.maskScratch || proc.maskScratch.length < pxCount) {
            proc.maskScratch = [NSMutableData dataWithLength:pxCount];
        }
        uint8_t *maskBuf = (uint8_t *)proc.maskScratch.mutableBytes;

        // Flip mask to match top-down RGBA bitmap layout and render single-channel linear alpha.
        CGAffineTransform flip = CGAffineTransformMake(1.0, 0.0, 0.0, -1.0, 0.0, (CGFloat)height);
        CIImage *flippedMask = [mask imageByApplyingTransform:flip];
        [proc.ciContext render:flippedMask
                      toBitmap:maskBuf
                      rowBytes:(size_t)width
                        bounds:CGRectMake(0, 0, width, height)
                        format:kCIFormatR8
                    colorSpace:NULL];

        // Preserve straight RGB from the camera frame (no dark premultiplication halo)
        // and write the feathered person mask directly into the alpha channel.
        memcpy(out_rgba, in_rgba, pxCount * 4);
        for (size_t i = 0; i < pxCount; i++) {
            out_rgba[i * 4 + 3] = maskBuf[i];
        }
        return 1;
    }
}

// ---------------------------------------------------------------------------
// Image File Decoder (PNG, JPEG, HEIC, WebP via ImageIO)
// ---------------------------------------------------------------------------

uint8_t *recordit_decode_image_rgba(const char *path, uint32_t max_edge, uint32_t *out_w, uint32_t *out_h) {
    if (!path || !out_w || !out_h) return NULL;
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
        CGImageSourceRef src = CGImageSourceCreateWithURL((__bridge CFURLRef)url, NULL);
        if (!src) return NULL;

        NSDictionary *opts = @{
            (NSString *)kCGImageSourceCreateThumbnailFromImageAlways: @YES,
            (NSString *)kCGImageSourceThumbnailMaxPixelSize: @(max_edge > 0 ? max_edge : 1920),
            (NSString *)kCGImageSourceCreateThumbnailWithTransform: @YES,
        };
        CGImageRef img = CGImageSourceCreateThumbnailAtIndex(src, 0, (__bridge CFDictionaryRef)opts);
        CFRelease(src);
        if (!img) return NULL;

        uint32_t w = (uint32_t)CGImageGetWidth(img);
        uint32_t h = (uint32_t)CGImageGetHeight(img);
        if (w == 0 || h == 0) {
            CGImageRelease(img);
            return NULL;
        }

        size_t len = (size_t)w * (size_t)h * 4;
        uint8_t *buf = (uint8_t *)malloc(len);
        if (!buf) {
            CGImageRelease(img);
            return NULL;
        }

        CGColorSpaceRef cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef ctx = CGBitmapContextCreate(
            buf,
            w,
            h,
            8,
            (size_t)w * 4,
            cs,
            kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big
        );
        CGColorSpaceRelease(cs);
        if (!ctx) {
            free(buf);
            CGImageRelease(img);
            return NULL;
        }
        CGContextDrawImage(ctx, CGRectMake(0, 0, w, h), img);
        CGContextRelease(ctx);
        CGImageRelease(img);

        *out_w = w;
        *out_h = h;
        return buf;
    }
}

void recordit_free_buffer(uint8_t *ptr) {
    free(ptr);
}

// ---------------------------------------------------------------------------
// Looping Custom Video Background Player (AVAssetReader)
// ---------------------------------------------------------------------------

@interface RecorditVideoBg : NSObject
@property (nonatomic, strong) NSURL *url;
@property (nonatomic, strong) AVURLAsset *asset;
@property (nonatomic, strong) AVAssetReader *reader;
@property (nonatomic, strong) AVAssetReaderTrackOutput *output;
@property (nonatomic, assign) double fps;
@property (nonatomic, assign) uint32_t width;
@property (nonatomic, assign) uint32_t height;
@end

@implementation RecorditVideoBg

- (BOOL)resetReader {
    AVAssetTrack *track = [self.asset tracksWithMediaType:AVMediaTypeVideo].firstObject;
    if (!track) return NO;

    NSError *err = nil;
    AVAssetReader *reader = [[AVAssetReader alloc] initWithAsset:self.asset error:&err];
    if (!reader || err) return NO;

    NSDictionary *settings = @{
        (NSString *)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_32BGRA),
    };
    AVAssetReaderTrackOutput *out =
        [[AVAssetReaderTrackOutput alloc] initWithTrack:track outputSettings:settings];
    out.alwaysCopiesSampleData = NO;
    if (![reader canAddOutput:out]) return NO;
    [reader addOutput:out];
    if (![reader startReading]) return NO;

    self.reader = reader;
    self.output = out;
    float rate = track.nominalFrameRate;
    self.fps = (rate >= 5.0f && rate <= 120.0f) ? (double)rate : 30.0;
    return YES;
}

@end

void *recordit_videobg_open(const char *path, double *out_fps) {
    if (!path) return NULL;
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:url options:nil];
        if ([asset tracksWithMediaType:AVMediaTypeVideo].count == 0) {
            return NULL;
        }
        RecorditVideoBg *bg = [[RecorditVideoBg alloc] init];
        bg.url = url;
        bg.asset = asset;
        if (![bg resetReader]) return NULL;
        if (out_fps) *out_fps = bg.fps;
        return (__bridge_retained void *)bg;
    }
}

uint8_t *recordit_videobg_next_rgba(void *handle, uint32_t *out_w, uint32_t *out_h) {
    if (!handle || !out_w || !out_h) return NULL;
    @autoreleasepool {
        RecorditVideoBg *bg = (__bridge RecorditVideoBg *)handle;
        CMSampleBufferRef sb = [bg.output copyNextSampleBuffer];
        if (!sb) {
            // Loop cleanly back to the start of the video.
            if (![bg resetReader]) return NULL;
            sb = [bg.output copyNextSampleBuffer];
            if (!sb) return NULL;
        }

        CVImageBufferRef pb = CMSampleBufferGetImageBuffer(sb);
        if (!pb) {
            CFRelease(sb);
            return NULL;
        }
        CVPixelBufferLockBaseAddress(pb, kCVPixelBufferLock_ReadOnly);
        uint32_t w = (uint32_t)CVPixelBufferGetWidth(pb);
        uint32_t h = (uint32_t)CVPixelBufferGetHeight(pb);
        size_t stride = CVPixelBufferGetBytesPerRow(pb);
        const uint8_t *base = (const uint8_t *)CVPixelBufferGetBaseAddress(pb);

        uint8_t *rgba = NULL;
        if (base && w > 0 && h > 0) {
            rgba = (uint8_t *)malloc((size_t)w * (size_t)h * 4);
            if (rgba) {
                for (uint32_t y = 0; y < h; y++) {
                    const uint8_t *s = base + (size_t)y * stride;
                    uint8_t *d = rgba + (size_t)y * (size_t)w * 4;
                    for (uint32_t x = 0; x < w; x++) {
                        d[x * 4] = s[x * 4 + 2];
                        d[x * 4 + 1] = s[x * 4 + 1];
                        d[x * 4 + 2] = s[x * 4];
                        d[x * 4 + 3] = 255;
                    }
                }
                *out_w = w;
                *out_h = h;
            }
        }
        CVPixelBufferUnlockBaseAddress(pb, kCVPixelBufferLock_ReadOnly);
        CFRelease(sb);
        return rgba;
    }
}

void recordit_videobg_close(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        RecorditVideoBg *bg = (__bridge_transfer RecorditVideoBg *)handle;
        [bg.reader cancelReading];
    }
}

// ---------------------------------------------------------------------------
// Native macOS File Picker (NSOpenPanel) for Background Images & Videos
// ---------------------------------------------------------------------------

int32_t recordit_pick_media_file(uint8_t is_video, char *out_path, size_t out_cap) {
    if (!out_path || out_cap == 0) return 0;
    out_path[0] = '\0';

    __block NSString *picked = nil;
    void (^runPanel)(void) = ^{
        @autoreleasepool {
            NSOpenPanel *panel = [NSOpenPanel openPanel];
            panel.canChooseFiles = YES;
            panel.canChooseDirectories = NO;
            panel.allowsMultipleSelection = NO;
            panel.title = is_video
                ? @"Choose Custom Video Background"
                : @"Choose Custom Image Background";
            panel.prompt = @"Use Background";
            if (is_video) {
                panel.allowedContentTypes = @[UTTypeMPEG4Movie, UTTypeQuickTimeMovie, UTTypeMovie];
            } else {
                panel.allowedContentTypes = @[UTTypeImage];
            }
            if ([panel runModal] == NSModalResponseOK && panel.URL) {
                picked = panel.URL.path;
            }
        }
    };

    if ([NSThread isMainThread]) {
        runPanel();
    } else {
        dispatch_sync(dispatch_get_main_queue(), runPanel);
    }

    if (picked && picked.length > 0) {
        const char *utf8 = picked.UTF8String;
        if (utf8 && strlen(utf8) + 1 <= out_cap) {
            strcpy(out_path, utf8);
            return 1;
        }
    }
    return 0;
}

// ---------------------------------------------------------------------------
// Live macOS Dock Icon Switcher & In-Memory PNG Decoder
// ---------------------------------------------------------------------------

void recordit_set_dock_icon_png(const uint8_t *png_bytes, size_t len) {
    if (!png_bytes || len == 0) return;
    @autoreleasepool {
        NSData *data = [NSData dataWithBytes:png_bytes length:len];
        NSImage *img = [[NSImage alloc] initWithData:data];
        if (!img) return;
        void (^applyIcon)(void) = ^{
            if (NSApp) {
                [NSApp setApplicationIconImage:img];
            }
        };
        if ([NSThread isMainThread]) {
            applyIcon();
        } else {
            dispatch_async(dispatch_get_main_queue(), applyIcon);
        }
    }
}

uint8_t *recordit_decode_image_bytes_rgba(
    const uint8_t *bytes,
    size_t len,
    uint32_t *out_w,
    uint32_t *out_h
) {
    if (!bytes || len == 0 || !out_w || !out_h) return NULL;
    @autoreleasepool {
        CFDataRef cfData = CFDataCreate(kCFAllocatorDefault, bytes, (CFIndex)len);
        if (!cfData) return NULL;
        CGImageSourceRef src = CGImageSourceCreateWithData(cfData, NULL);
        CFRelease(cfData);
        if (!src) return NULL;

        CGImageRef img = CGImageSourceCreateImageAtIndex(src, 0, NULL);
        CFRelease(src);
        if (!img) return NULL;

        uint32_t w = (uint32_t)CGImageGetWidth(img);
        uint32_t h = (uint32_t)CGImageGetHeight(img);
        if (w == 0 || h == 0) {
            CGImageRelease(img);
            return NULL;
        }

        size_t bufLen = (size_t)w * (size_t)h * 4;
        uint8_t *buf = (uint8_t *)calloc(1, bufLen);
        if (!buf) {
            CGImageRelease(img);
            return NULL;
        }

        CGColorSpaceRef cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef ctx = CGBitmapContextCreate(
            buf,
            w,
            h,
            8,
            (size_t)w * 4,
            cs,
            kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big
        );
        CGColorSpaceRelease(cs);
        if (!ctx) {
            free(buf);
            CGImageRelease(img);
            return NULL;
        }
        CGContextDrawImage(ctx, CGRectMake(0, 0, w, h), img);
        CGContextRelease(ctx);
        CGImageRelease(img);

        // Unpremultiply so straight RGBA8 compositors (e.g. Rune Pixels) preserve bright glows cleanly.
        for (size_t i = 0; i < (size_t)w * (size_t)h; i++) {
            uint8_t a = buf[i * 4 + 3];
            if (a > 0 && a < 255) {
                uint32_t r = ((uint32_t)buf[i * 4] * 255u) / a;
                uint32_t g = ((uint32_t)buf[i * 4 + 1] * 255u) / a;
                uint32_t b = ((uint32_t)buf[i * 4 + 2] * 255u) / a;
                buf[i * 4] = r > 255 ? 255 : (uint8_t)r;
                buf[i * 4 + 1] = g > 255 ? 255 : (uint8_t)g;
                buf[i * 4 + 2] = b > 255 ? 255 : (uint8_t)b;
            }
        }

        *out_w = w;
        *out_h = h;
        return buf;
    }
}
