#import <AVFoundation/AVFoundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#import <IOKit/IOKitLib.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>

#include <mach/mach.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>

typedef void (*RecorditVideoCallback)(
    void *user_data,
    const uint8_t *bgra_data,
    uint32_t width,
    uint32_t height,
    uint32_t bytes_per_row,
    int32_t rotation_deg,
    uint64_t pts_ns
);

typedef void (*RecorditAudioCallback)(
    void *user_data,
    const float *interleaved_stereo,
    uint32_t frame_count,
    uint32_t sample_rate,
    uint64_t pts_ns
);

typedef void (*RecorditCameraEnumCallback)(
    void *user_data,
    const char *unique_id,
    const char *name,
    uint8_t is_phone_or_continuity
);

typedef void (*RecorditDisplayEnumCallback)(
    void *user_data,
    uint32_t display_id,
    const char *name,
    uint32_t width,
    uint32_t height,
    uint8_t is_main
);

typedef void (*RecorditWindowEnumCallback)(
    void *user_data,
    uint32_t window_id,
    const char *app_name,
    const char *title,
    uint32_t width,
    uint32_t height
);

typedef void (*RecorditAppEnumCallback)(
    void *user_data,
    int32_t pid,
    const char *bundle_id,
    const char *app_name
);

static uint64_t cmtime_to_ns(CMTime t) {
    if (!CMTIME_IS_VALID(t) || t.timescale == 0) {
        return 0;
    }
    double sec = CMTimeGetSeconds(t);
    if (sec < 0.0) {
        return 0;
    }
    return (uint64_t)(sec * 1e9);
}

// ---------------------------------------------------------------------------
// Camera Enumeration & AVFoundation Capture
// ---------------------------------------------------------------------------

void recordit_enumerate_cameras(RecorditCameraEnumCallback cb, void *user_data) {
    @autoreleasepool {
        NSMutableArray<AVCaptureDeviceType> *types = [NSMutableArray arrayWithObject:AVCaptureDeviceTypeBuiltInWideAngleCamera];
        if (@available(macOS 14.0, *)) {
            [types addObject:AVCaptureDeviceTypeExternal];
            [types addObject:AVCaptureDeviceTypeContinuityCamera];
        } else {
            [types addObject:AVCaptureDeviceTypeExternalUnknown];
        }

        AVCaptureDeviceDiscoverySession *session =
            [AVCaptureDeviceDiscoverySession discoverySessionWithDeviceTypes:types
                                                                   mediaType:AVMediaTypeVideo
                                                                    position:AVCaptureDevicePositionUnspecified];
        for (AVCaptureDevice *dev in session.devices) {
            uint8_t is_phone = 0;
            if (@available(macOS 14.0, *)) {
                if ([dev.deviceType isEqualToString:AVCaptureDeviceTypeContinuityCamera]) {
                    is_phone = 1;
                }
            }
            NSString *lower = dev.localizedName.lowercaseString;
            if ([lower containsString:@"iphone"] || [lower containsString:@"android"] ||
                [lower containsString:@"pixel"] || [lower containsString:@"galaxy"]) {
                is_phone = 1;
            }
            cb(user_data, dev.uniqueID.UTF8String, dev.localizedName.UTF8String, is_phone);
        }
    }
}

@interface RecorditCameraCapture : NSObject <AVCaptureVideoDataOutputSampleBufferDelegate>
@property (nonatomic, strong) AVCaptureSession *session;
@property (nonatomic, strong) dispatch_queue_t queue;
@property (nonatomic, assign) RecorditVideoCallback callback;
@property (nonatomic, assign) void *userData;
@end

@implementation RecorditCameraCapture

- (void)captureOutput:(AVCaptureOutput *)output
didOutputSampleBuffer:(CMSampleBufferRef)sampleBuffer
       fromConnection:(AVCaptureConnection *)connection {
    (void)output;
    if (!self.callback) return;

    CVImageBufferRef pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer);
    if (!pixelBuffer) return;

    CVPixelBufferLockBaseAddress(pixelBuffer, kCVPixelBufferLock_ReadOnly);
    uint8_t *base = (uint8_t *)CVPixelBufferGetBaseAddress(pixelBuffer);
    uint32_t width = (uint32_t)CVPixelBufferGetWidth(pixelBuffer);
    uint32_t height = (uint32_t)CVPixelBufferGetHeight(pixelBuffer);
    uint32_t stride = (uint32_t)CVPixelBufferGetBytesPerRow(pixelBuffer);

    int32_t rotationDeg = 0;
    if (@available(macOS 14.0, *)) {
        CGFloat angle = connection.videoRotationAngle;
        rotationDeg = ((int32_t)llround(angle)) % 360;
        if (rotationDeg < 0) rotationDeg += 360;
    }

    uint64_t ptsNs = cmtime_to_ns(CMSampleBufferGetPresentationTimeStamp(sampleBuffer));
    if (base && width > 0 && height > 0) {
        self.callback(self.userData, base, width, height, stride, rotationDeg, ptsNs);
    }
    CVPixelBufferUnlockBaseAddress(pixelBuffer, kCVPixelBufferLock_ReadOnly);
}

@end

static BOOL is_running_in_app_bundle(void) {
    NSString *path = NSBundle.mainBundle.bundlePath;
    return [path hasSuffix:@".app"];
}

uint8_t recordit_is_app_bundle(void) {
    @autoreleasepool {
        return is_running_in_app_bundle() ? 1 : 0;
    }
}

// Returns: 1 = authorized, 0 = denied/restricted, 2 = needs .app bundle to prompt safely
uint8_t recordit_ensure_mic_permission(void) {
    @autoreleasepool {
        AVAuthorizationStatus auth = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
        if (auth == AVAuthorizationStatusAuthorized) return 1;
        if (auth == AVAuthorizationStatusNotDetermined) {
            if (!is_running_in_app_bundle()) {
                return 2;
            }
            dispatch_semaphore_t sem = dispatch_semaphore_create(0);
            __block BOOL granted = NO;
            [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL ok) {
                granted = ok;
                dispatch_semaphore_signal(sem);
            }];
            dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 15 * NSEC_PER_SEC));
            return granted ? 1 : 0;
        }
        return 0;
    }
}

void *recordit_camera_start(
    const char *device_id,
    RecorditVideoCallback callback,
    void *user_data
) {
    @autoreleasepool {
        AVAuthorizationStatus auth = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo];
        if (auth == AVAuthorizationStatusNotDetermined) {
            if (!is_running_in_app_bundle()) {
                return NULL;
            }
            dispatch_semaphore_t sem = dispatch_semaphore_create(0);
            __block BOOL granted = NO;
            [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL ok) {
                granted = ok;
                dispatch_semaphore_signal(sem);
            }];
            dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 15 * NSEC_PER_SEC));
            if (!granted) return NULL;
        } else if (auth != AVAuthorizationStatusAuthorized) {
            return NULL;
        }

        AVCaptureDevice *device = nil;
        if (device_id && device_id[0] != '\0') {
            device = [AVCaptureDevice deviceWithUniqueID:[NSString stringWithUTF8String:device_id]];
        }
        if (!device) {
            device = [AVCaptureDevice defaultDeviceWithMediaType:AVMediaTypeVideo];
        }
        if (!device) return NULL;

        NSError *err = nil;
        AVCaptureDeviceInput *input = [AVCaptureDeviceInput deviceInputWithDevice:device error:&err];
        if (!input || err) return NULL;

        RecorditCameraCapture *cap = [[RecorditCameraCapture alloc] init];
        cap.callback = callback;
        cap.userData = user_data;
        cap.queue = dispatch_queue_create("com.recordit.camera", DISPATCH_QUEUE_SERIAL);

        AVCaptureSession *session = [[AVCaptureSession alloc] init];
        [session beginConfiguration];
        // 720p gives crisp talking-head & split-screen quality while cutting ISP, Vision AI,
        // and RGBA conversion cost by >2.2x compared to 1080p.
        if ([session canSetSessionPreset:AVCaptureSessionPreset1280x720]) {
            session.sessionPreset = AVCaptureSessionPreset1280x720;
        } else if ([session canSetSessionPreset:AVCaptureSessionPreset1920x1080]) {
            session.sessionPreset = AVCaptureSessionPreset1920x1080;
        }

        if (![session canAddInput:input]) {
            [session commitConfiguration];
            return NULL;
        }
        [session addInput:input];

        AVCaptureVideoDataOutput *output = [[AVCaptureVideoDataOutput alloc] init];
        output.alwaysDiscardsLateVideoFrames = YES;
        output.videoSettings = @{
            (NSString *)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_32BGRA),
        };
        [output setSampleBufferDelegate:cap queue:cap.queue];

        if (![session canAddOutput:output]) {
            [session commitConfiguration];
            return NULL;
        }
        [session addOutput:output];
        [session commitConfiguration];

        cap.session = session;
        [session startRunning];
        return (__bridge_retained void *)cap;
    }
}

void recordit_camera_stop(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        RecorditCameraCapture *cap = (__bridge_transfer RecorditCameraCapture *)handle;
        cap.callback = NULL;
        [cap.session stopRunning];
    }
}

// ---------------------------------------------------------------------------
// ScreenCaptureKit Enumeration & Capture (Video + System Audio)
// ---------------------------------------------------------------------------

uint8_t recordit_has_screen_permission(void) {
    return CGPreflightScreenCaptureAccess() ? 1 : 0;
}

uint8_t recordit_request_screen_permission(void) {
    if (CGPreflightScreenCaptureAccess()) {
        return 1;
    }
    return CGRequestScreenCaptureAccess() ? 1 : 0;
}

static SCShareableContent *fetch_shareable_content(void) {
    if (!CGPreflightScreenCaptureAccess()) {
        return nil;
    }
    __block SCShareableContent *result = nil;
    dispatch_semaphore_t sem = dispatch_semaphore_create(0);
    [SCShareableContent getShareableContentExcludingDesktopWindows:YES
                                               onScreenWindowsOnly:YES
                                                 completionHandler:^(SCShareableContent *content, NSError *error) {
        if (!error) {
            result = content;
        }
        dispatch_semaphore_signal(sem);
    }];
    dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC));
    return result;
}

void recordit_enumerate_displays(RecorditDisplayEnumCallback cb, void *user_data) {
    @autoreleasepool {
        SCShareableContent *content = fetch_shareable_content();
        if (!content) return;

        CGDirectDisplayID mainId = CGMainDisplayID();
        NSUInteger idx = 1;
        for (SCDisplay *disp in content.displays) {
            uint8_t isMain = (disp.displayID == mainId) ? 1 : 0;
            NSString *label = isMain
                ? [NSString stringWithFormat:@"Main Display (%ldx%ld)", (long)disp.width, (long)disp.height]
                : [NSString stringWithFormat:@"Display %lu (%ldx%ld)", (unsigned long)idx, (long)disp.width, (long)disp.height];
            cb(user_data, (uint32_t)disp.displayID, label.UTF8String, (uint32_t)disp.width, (uint32_t)disp.height, isMain);
            idx++;
        }
    }
}

void recordit_enumerate_windows(RecorditWindowEnumCallback cb, void *user_data) {
    @autoreleasepool {
        SCShareableContent *content = fetch_shareable_content();
        if (!content) return;

        pid_t myPid = getpid();
        for (SCWindow *win in content.windows) {
            if (!win.isOnScreen) continue;
            if (win.owningApplication && win.owningApplication.processID == myPid) continue;
            if (win.frame.size.width < 120 || win.frame.size.height < 80) continue;
            NSString *appName = win.owningApplication.applicationName ?: @"App";
            NSString *title = win.title ?: @"";
            if (title.length == 0) continue;
            cb(
                user_data,
                (uint32_t)win.windowID,
                appName.UTF8String,
                title.UTF8String,
                (uint32_t)win.frame.size.width,
                (uint32_t)win.frame.size.height
            );
        }
    }
}

void recordit_enumerate_audio_apps(RecorditAppEnumCallback cb, void *user_data) {
    @autoreleasepool {
        SCShareableContent *content = fetch_shareable_content();
        if (!content) return;

        pid_t myPid = getpid();
        NSMutableSet<NSNumber *> *seen = [NSMutableSet set];
        for (SCRunningApplication *app in content.applications) {
            if (app.processID == myPid) continue;
            if (!app.applicationName || app.applicationName.length == 0) continue;
            NSNumber *key = @(app.processID);
            if ([seen containsObject:key]) continue;
            [seen addObject:key];
            NSString *bid = app.bundleIdentifier ?: @"";
            cb(user_data, (int32_t)app.processID, bid.UTF8String, app.applicationName.UTF8String);
        }
    }
}

@interface RecorditScreenCapture : NSObject <SCStreamOutput, SCStreamDelegate>
@property (nonatomic, strong) SCStream *stream;
@property (nonatomic, strong) SCStreamConfiguration *config;
@property (nonatomic, strong) dispatch_queue_t videoQueue;
@property (nonatomic, strong) dispatch_queue_t audioQueue;
@property (nonatomic, assign) RecorditVideoCallback videoCallback;
@property (nonatomic, assign) RecorditAudioCallback audioCallback;
@property (nonatomic, assign) void *userData;
@end

@implementation RecorditScreenCapture

- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    (void)stream;
    (void)error;
}

- (void)stream:(SCStream *)stream
didOutputSampleBuffer:(CMSampleBufferRef)sampleBuffer
        ofType:(SCStreamOutputType)type {
    (void)stream;
    if (!CMSampleBufferIsValid(sampleBuffer)) return;

    if (type == SCStreamOutputTypeScreen) {
        if (!self.videoCallback) return;

        CFArrayRef attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, false);
        if (attachments && CFArrayGetCount(attachments) > 0) {
            CFDictionaryRef dict = (CFDictionaryRef)CFArrayGetValueAtIndex(attachments, 0);
            CFNumberRef statusNum = (CFNumberRef)CFDictionaryGetValue(dict, (__bridge const void *)SCStreamFrameInfoStatus);
            if (statusNum) {
                NSInteger status = 0;
                CFNumberGetValue(statusNum, kCFNumberNSIntegerType, &status);
                if (status != SCFrameStatusComplete) return;
            }
        }

        CVImageBufferRef pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer);
        if (!pixelBuffer) return;

        CVPixelBufferLockBaseAddress(pixelBuffer, kCVPixelBufferLock_ReadOnly);
        uint8_t *base = (uint8_t *)CVPixelBufferGetBaseAddress(pixelBuffer);
        uint32_t width = (uint32_t)CVPixelBufferGetWidth(pixelBuffer);
        uint32_t height = (uint32_t)CVPixelBufferGetHeight(pixelBuffer);
        uint32_t stride = (uint32_t)CVPixelBufferGetBytesPerRow(pixelBuffer);
        uint64_t ptsNs = cmtime_to_ns(CMSampleBufferGetPresentationTimeStamp(sampleBuffer));
        if (base && width > 0 && height > 0) {
            self.videoCallback(self.userData, base, width, height, stride, 0, ptsNs);
        }
        CVPixelBufferUnlockBaseAddress(pixelBuffer, kCVPixelBufferLock_ReadOnly);
    } else if (type == SCStreamOutputTypeAudio) {
        if (!self.audioCallback) return;

        CMFormatDescriptionRef fmt = CMSampleBufferGetFormatDescription(sampleBuffer);
        const AudioStreamBasicDescription *asbd = CMAudioFormatDescriptionGetStreamBasicDescription(fmt);
        if (!asbd || !(asbd->mFormatFlags & kAudioFormatFlagIsFloat)) return;

        size_t ablSize = 0;
        CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
            sampleBuffer, &ablSize, NULL, 0, NULL, NULL, 0, NULL
        );
        if (ablSize == 0) return;

        AudioBufferList *abl = (AudioBufferList *)malloc(ablSize);
        if (!abl) return;
        CMBlockBufferRef blockBuffer = NULL;
        OSStatus st = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(
            sampleBuffer,
            NULL,
            abl,
            ablSize,
            NULL,
            NULL,
            kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment,
            &blockBuffer
        );
        if (st == noErr && abl->mNumberBuffers > 0) {
            uint64_t ptsNs = cmtime_to_ns(CMSampleBufferGetPresentationTimeStamp(sampleBuffer));
            uint32_t sampleRate = (uint32_t)asbd->mSampleRate;
            if (asbd->mFormatFlags & kAudioFormatFlagIsNonInterleaved) {
                uint32_t frames = abl->mBuffers[0].mDataByteSize / sizeof(float);
                if (frames > 0 && frames <= 48000) {
                    float *interleaved = (float *)malloc((size_t)frames * 2 * sizeof(float));
                    if (interleaved) {
                        const float *left = (const float *)abl->mBuffers[0].mData;
                        const float *right = (abl->mNumberBuffers > 1)
                            ? (const float *)abl->mBuffers[1].mData
                            : left;
                        for (uint32_t i = 0; i < frames; i++) {
                            interleaved[i * 2] = left[i];
                            interleaved[i * 2 + 1] = right[i];
                        }
                        self.audioCallback(self.userData, interleaved, frames, sampleRate, ptsNs);
                        free(interleaved);
                    }
                }
            } else {
                uint32_t channels = asbd->mChannelsPerFrame;
                if (channels == 2) {
                    uint32_t frames = abl->mBuffers[0].mDataByteSize / (2 * sizeof(float));
                    if (frames > 0) {
                        self.audioCallback(self.userData, (const float *)abl->mBuffers[0].mData, frames, sampleRate, ptsNs);
                    }
                }
            }
        }
        if (blockBuffer) CFRelease(blockBuffer);
        free(abl);
    }
}

@end

// target_kind: 0 = display, 1 = window, 2 = normalized region on display
void *recordit_screen_start(
    uint32_t target_kind,
    uint32_t target_id,
    float region_x,
    float region_y,
    float region_w,
    float region_h,
    uint32_t fps,
    uint8_t capture_audio,
    RecorditVideoCallback video_cb,
    RecorditAudioCallback audio_cb,
    void *user_data
) {
    @autoreleasepool {
        SCShareableContent *content = fetch_shareable_content();
        if (!content || content.displays.count == 0) return NULL;

        SCContentFilter *filter = nil;
        CGFloat srcW = 1920;
        CGFloat srcH = 1080;

        if (target_kind == 1) {
            SCWindow *targetWin = nil;
            for (SCWindow *w in content.windows) {
                if ((uint32_t)w.windowID == target_id) {
                    targetWin = w;
                    break;
                }
            }
            if (!targetWin) return NULL;
            filter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:targetWin];
            srcW = targetWin.frame.size.width;
            srcH = targetWin.frame.size.height;
        } else {
            SCDisplay *targetDisp = nil;
            for (SCDisplay *d in content.displays) {
                if ((uint32_t)d.displayID == target_id) {
                    targetDisp = d;
                    break;
                }
            }
            if (!targetDisp) {
                targetDisp = content.displays.firstObject;
            }
            // Exclude Recordit's own windows so floating indicators never pollute recordings.
            pid_t myPid = getpid();
            NSMutableArray<SCWindow *> *excluded = [NSMutableArray array];
            for (SCWindow *w in content.windows) {
                if (w.owningApplication && w.owningApplication.processID == myPid) {
                    [excluded addObject:w];
                }
            }
            filter = [[SCContentFilter alloc] initWithDisplay:targetDisp excludingWindows:excluded];
            srcW = (CGFloat)targetDisp.width;
            srcH = (CGFloat)targetDisp.height;
        }

        SCStreamConfiguration *cfg = [[SCStreamConfiguration alloc] init];
        cfg.pixelFormat = kCVPixelFormatType_32BGRA;
        cfg.showsCursor = YES;
        cfg.minimumFrameInterval = CMTimeMake(1, (int32_t)(fps > 0 ? fps : 30));
        cfg.queueDepth = 2;

        if (target_kind == 2 && region_w > 0.05f && region_h > 0.05f) {
            CGRect r = CGRectMake(
                srcW * (CGFloat)region_x,
                srcH * (CGFloat)region_y,
                srcW * (CGFloat)region_w,
                srcH * (CGFloat)region_h
            );
            cfg.sourceRect = r;
            cfg.width = ((size_t)r.size.width) & ~(size_t)1;
            cfg.height = ((size_t)r.size.height) & ~(size_t)1;
        } else {
            // Cap capture resolution at 1920 on long edge for smooth real-time compositing,
            // scaling cleanly when on Retina displays.
            CGFloat scale = 1.0;
            if (srcW > 1920.0) scale = 1920.0 / srcW;
            cfg.width = ((size_t)(srcW * scale)) & ~(size_t)1;
            cfg.height = ((size_t)(srcH * scale)) & ~(size_t)1;
        }
        if (cfg.width < 320) cfg.width = 320;
        if (cfg.height < 240) cfg.height = 240;

        cfg.capturesAudio = capture_audio ? YES : NO;
        if (capture_audio) {
            cfg.sampleRate = 48000;
            cfg.channelCount = 2;
            cfg.excludesCurrentProcessAudio = YES;
        }

        RecorditScreenCapture *cap = [[RecorditScreenCapture alloc] init];
        cap.videoCallback = video_cb;
        cap.audioCallback = audio_cb;
        cap.userData = user_data;
        cap.videoQueue = dispatch_queue_create("com.recordit.screen.video", DISPATCH_QUEUE_SERIAL);
        cap.audioQueue = dispatch_queue_create("com.recordit.screen.audio", DISPATCH_QUEUE_SERIAL);

        SCStream *stream = [[SCStream alloc] initWithFilter:filter configuration:cfg delegate:cap];
        NSError *err = nil;
        [stream addStreamOutput:cap type:SCStreamOutputTypeScreen sampleHandlerQueue:cap.videoQueue error:&err];
        if (err) return NULL;

        if (capture_audio) {
            [stream addStreamOutput:cap type:SCStreamOutputTypeAudio sampleHandlerQueue:cap.audioQueue error:&err];
            if (err) return NULL;
        }

        __block BOOL started = NO;
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        [stream startCaptureWithCompletionHandler:^(NSError *startErr) {
            started = (startErr == nil);
            dispatch_semaphore_signal(sem);
        }];
        dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC));
        if (!started) return NULL;

        cap.stream = stream;
        cap.config = cfg;
        return (__bridge_retained void *)cap;
    }
}

void recordit_screen_set_fps(void *handle, uint32_t fps) {
    if (!handle || fps == 0) return;
    @autoreleasepool {
        RecorditScreenCapture *cap = (__bridge RecorditScreenCapture *)handle;
        if (cap.stream && cap.config) {
            cap.config.minimumFrameInterval = CMTimeMake(1, (int32_t)fps);
            [cap.stream updateConfiguration:cap.config completionHandler:nil];
        }
    }
}

void recordit_screen_stop(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        RecorditScreenCapture *cap = (__bridge_transfer RecorditScreenCapture *)handle;
        cap.videoCallback = NULL;
        cap.audioCallback = NULL;
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        [cap.stream stopCaptureWithCompletionHandler:^(NSError *err) {
            (void)err;
            dispatch_semaphore_signal(sem);
        }];
        dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 2 * NSEC_PER_SEC));
    }
}

void *recordit_app_audio_start(
    int32_t target_pid,
    RecorditAudioCallback audio_cb,
    void *user_data
) {
    @autoreleasepool {
        SCShareableContent *content = fetch_shareable_content();
        if (!content || content.displays.count == 0) return NULL;

        SCRunningApplication *targetApp = nil;
        for (SCRunningApplication *app in content.applications) {
            if (app.processID == target_pid) {
                targetApp = app;
                break;
            }
        }
        if (!targetApp) return NULL;

        SCDisplay *disp = content.displays.firstObject;
        SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:disp
                                                     includingApplications:@[targetApp]
                                                          exceptingWindows:@[]];

        SCStreamConfiguration *cfg = [[SCStreamConfiguration alloc] init];
        cfg.width = 2;
        cfg.height = 2;
        cfg.minimumFrameInterval = CMTimeMake(1, 1);
        cfg.capturesAudio = YES;
        cfg.sampleRate = 48000;
        cfg.channelCount = 2;
        cfg.excludesCurrentProcessAudio = YES;

        RecorditScreenCapture *cap = [[RecorditScreenCapture alloc] init];
        cap.videoCallback = NULL;
        cap.audioCallback = audio_cb;
        cap.userData = user_data;
        cap.audioQueue = dispatch_queue_create("com.recordit.app.audio", DISPATCH_QUEUE_SERIAL);

        SCStream *stream = [[SCStream alloc] initWithFilter:filter configuration:cfg delegate:cap];
        NSError *err = nil;
        [stream addStreamOutput:cap type:SCStreamOutputTypeAudio sampleHandlerQueue:cap.audioQueue error:&err];
        if (err) return NULL;

        __block BOOL started = NO;
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        [stream startCaptureWithCompletionHandler:^(NSError *startErr) {
            started = (startErr == nil);
            dispatch_semaphore_signal(sem);
        }];
        dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC));
        if (!started) return NULL;

        cap.stream = stream;
        cap.config = cfg;
        return (__bridge_retained void *)cap;
    }
}

void recordit_app_audio_stop(void *handle) {
    recordit_screen_stop(handle);
}

// ---------------------------------------------------------------------------
// Live macOS Process & System Telemetry (RAM, CPU time, Apple Silicon GPU %)
// ---------------------------------------------------------------------------

uint64_t recordit_read_process_ram_bytes(void) {
    task_vm_info_data_t vmInfo;
    mach_msg_type_number_t count = TASK_VM_INFO_COUNT;
    kern_return_t kr = task_info(mach_task_self(), TASK_VM_INFO, (task_info_t)&vmInfo, &count);
    if (kr == KERN_SUCCESS) {
        return (uint64_t)vmInfo.phys_footprint;
    }
    return 0;
}

uint64_t recordit_read_process_cpu_time_us(void) {
    struct rusage ru;
    if (getrusage(RUSAGE_SELF, &ru) == 0) {
        uint64_t user_us = (uint64_t)ru.ru_utime.tv_sec * 1000000ULL + (uint64_t)ru.ru_utime.tv_usec;
        uint64_t sys_us = (uint64_t)ru.ru_stime.tv_sec * 1000000ULL + (uint64_t)ru.ru_stime.tv_usec;
        return user_us + sys_us;
    }
    return 0;
}

int32_t recordit_read_gpu_utilization_pct(void) {
    @autoreleasepool {
        io_iterator_t iterator = 0;
        kern_return_t kr = IOServiceGetMatchingServices(
            kIOMainPortDefault,
            IOServiceMatching("IOAccelerator"),
            &iterator
        );
        if (kr != KERN_SUCCESS || !iterator) {
            return -1;
        }

        int32_t maxUtil = -1;
        io_registry_entry_t service = 0;
        while ((service = IOIteratorNext(iterator)) != 0) {
            CFMutableDictionaryRef props = NULL;
            if (IORegistryEntryCreateCFProperties(service, &props, kCFAllocatorDefault, 0) == KERN_SUCCESS && props) {
                NSDictionary *dict = (__bridge NSDictionary *)props;
                NSDictionary *perf = dict[@"PerformanceStatistics"];
                if ([perf isKindOfClass:[NSDictionary class]]) {
                    NSNumber *val = perf[@"Device Utilization %"];
                    if (!val) val = perf[@"Renderer Utilization %"];
                    if ([val isKindOfClass:[NSNumber class]]) {
                        int32_t pct = [val intValue];
                        if (pct > maxUtil) maxUtil = pct;
                    }
                }
                CFRelease(props);
            }
            IOObjectRelease(service);
        }
        IOObjectRelease(iterator);
        return maxUtil;
    }
}
