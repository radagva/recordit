#import <AVFoundation/AVFoundation.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

@interface RecorditMp4Encoder : NSObject
@property (nonatomic, strong) AVAssetWriter *writer;
@property (nonatomic, strong) AVAssetWriterInput *videoInput;
@property (nonatomic, strong) AVAssetWriterInputPixelBufferAdaptor *adaptor;
@property (nonatomic, strong) AVAssetWriterInput *audioInput;
@property (nonatomic, assign) CMAudioFormatDescriptionRef audioFormatDesc;
@property (nonatomic, assign) uint32_t width;
@property (nonatomic, assign) uint32_t height;
@property (nonatomic, assign) BOOL sessionStarted;
@property (nonatomic, assign) uint64_t startPtsNs;
@property (nonatomic, assign) int64_t audioSampleOffset;
@end

@implementation RecorditMp4Encoder
- (void)dealloc {
    if (_audioFormatDesc) {
        CFRelease(_audioFormatDesc);
        _audioFormatDesc = NULL;
    }
}
@end

void *recordit_encoder_create(
    const char *output_path,
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    uint32_t bitrate_bps
) {
    @autoreleasepool {
        if (!output_path || width < 2 || height < 2) return NULL;

        NSString *pathStr = [NSString stringWithUTF8String:output_path];
        NSURL *url = [NSURL fileURLWithPath:pathStr];
        [[NSFileManager defaultManager] removeItemAtURL:url error:nil];

        NSError *err = nil;
        AVAssetWriter *writer = [AVAssetWriter assetWriterWithURL:url fileType:AVFileTypeMPEG4 error:&err];
        if (!writer || err) {
            fprintf(stderr, "[recordit-encode] assetWriterWithURL failed: %s\n", err.localizedDescription.UTF8String);
            return NULL;
        }
        writer.shouldOptimizeForNetworkUse = YES;

        uint32_t targetBitrate = bitrate_bps > 0 ? bitrate_bps : 10000000;
        NSDictionary *videoSettings = @{
            AVVideoCodecKey: AVVideoCodecTypeH264,
            AVVideoWidthKey: @(width),
            AVVideoHeightKey: @(height),
            AVVideoCompressionPropertiesKey: @{
                AVVideoAverageBitRateKey: @(targetBitrate),
                AVVideoMaxKeyFrameIntervalKey: @(fps > 0 ? fps * 2 : 60),
                AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel,
            },
        };
        AVAssetWriterInput *videoInput =
            [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeVideo outputSettings:videoSettings];
        videoInput.expectsMediaDataInRealTime = YES;

        NSDictionary *bufAttrs = @{
            (NSString *)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_32BGRA),
            (NSString *)kCVPixelBufferWidthKey: @(width),
            (NSString *)kCVPixelBufferHeightKey: @(height),
        };
        AVAssetWriterInputPixelBufferAdaptor *adaptor =
            [AVAssetWriterInputPixelBufferAdaptor assetWriterInputPixelBufferAdaptorWithAssetWriterInput:videoInput
                                                                             sourcePixelBufferAttributes:bufAttrs];

        if (![writer canAddInput:videoInput]) return NULL;
        [writer addInput:videoInput];

        NSDictionary *audioSettings = @{
            AVFormatIDKey: @(kAudioFormatMPEG4AAC),
            AVSampleRateKey: @(48000.0),
            AVNumberOfChannelsKey: @(2),
            AVEncoderBitRateKey: @(192000),
        };
        AVAssetWriterInput *audioInput =
            [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeAudio outputSettings:audioSettings];
        audioInput.expectsMediaDataInRealTime = YES;
        if (![writer canAddInput:audioInput]) return NULL;
        [writer addInput:audioInput];

        AudioStreamBasicDescription asbd;
        memset(&asbd, 0, sizeof(asbd));
        asbd.mSampleRate = 48000.0;
        asbd.mFormatID = kAudioFormatLinearPCM;
        asbd.mFormatFlags = kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked;
        asbd.mFramesPerPacket = 1;
        asbd.mChannelsPerFrame = 2;
        asbd.mBitsPerChannel = 32;
        asbd.mBytesPerFrame = 8;
        asbd.mBytesPerPacket = 8;

        CMAudioFormatDescriptionRef fmtDesc = NULL;
        OSStatus fmtStatus = CMAudioFormatDescriptionCreate(
            kCFAllocatorDefault, &asbd, 0, NULL, 0, NULL, NULL, &fmtDesc
        );
        if (fmtStatus != noErr || !fmtDesc) return NULL;

        if (![writer startWriting]) {
            fprintf(stderr, "[recordit-encode] startWriting failed: %s\n", writer.error.description.UTF8String);
            CFRelease(fmtDesc);
            return NULL;
        }

        RecorditMp4Encoder *enc = [[RecorditMp4Encoder alloc] init];
        enc.writer = writer;
        enc.videoInput = videoInput;
        enc.adaptor = adaptor;
        enc.audioInput = audioInput;
        enc.audioFormatDesc = fmtDesc;
        enc.width = width;
        enc.height = height;
        enc.sessionStarted = NO;
        enc.startPtsNs = 0;
        enc.audioSampleOffset = 0;

        return (__bridge_retained void *)enc;
    }
}

int32_t recordit_encoder_append_video_rgba(
    void *handle,
    const uint8_t *rgba_data,
    uint32_t width,
    uint32_t height,
    uint64_t pts_ns
) {
    if (!handle || !rgba_data) return -1;
    @autoreleasepool {
        RecorditMp4Encoder *enc = (__bridge RecorditMp4Encoder *)handle;
        if (enc.writer.status != AVAssetWriterStatusWriting) return -2;
        if (width != enc.width || height != enc.height) return -3;

        if (!enc.sessionStarted) {
            enc.sessionStarted = YES;
            enc.startPtsNs = pts_ns;
            [enc.writer startSessionAtSourceTime:kCMTimeZero];
        }

        if (!enc.videoInput.isReadyForMoreMediaData) {
            return 0; // Backpressure drop — normal in real-time capture
        }

        CVPixelBufferRef pxBuf = NULL;
        CVReturn cv = CVPixelBufferPoolCreatePixelBuffer(
            kCFAllocatorDefault, enc.adaptor.pixelBufferPool, &pxBuf
        );
        if (cv != kCVReturnSuccess || !pxBuf) return -4;

        CVPixelBufferLockBaseAddress(pxBuf, 0);
        uint8_t *dstBase = (uint8_t *)CVPixelBufferGetBaseAddress(pxBuf);
        size_t dstStride = CVPixelBufferGetBytesPerRow(pxBuf);
        size_t w = width;
        size_t h = height;

        // Swizzle RGBA -> BGRA row-by-row into VideoToolbox's native pixel buffer.
        for (size_t y = 0; y < h; y++) {
            const uint8_t *srcRow = rgba_data + y * w * 4;
            uint8_t *dstRow = dstBase + y * dstStride;
            for (size_t x = 0; x < w; x++) {
                size_t i = x * 4;
                dstRow[i] = srcRow[i + 2];     // B
                dstRow[i + 1] = srcRow[i + 1]; // G
                dstRow[i + 2] = srcRow[i];     // R
                dstRow[i + 3] = 255;           // A
            }
        }
        CVPixelBufferUnlockBaseAddress(pxBuf, 0);

        int64_t relNs = (pts_ns >= enc.startPtsNs) ? (int64_t)(pts_ns - enc.startPtsNs) : 0;
        CMTime pts = CMTimeMake(relNs, 1000000000);
        BOOL ok = [enc.adaptor appendPixelBuffer:pxBuf withPresentationTime:pts];
        CVPixelBufferRelease(pxBuf);
        return ok ? 1 : -5;
    }
}

int32_t recordit_encoder_append_audio_f32(
    void *handle,
    const float *interleaved_stereo,
    uint32_t frame_count
) {
    if (!handle || !interleaved_stereo || frame_count == 0) return 0;
    @autoreleasepool {
        RecorditMp4Encoder *enc = (__bridge RecorditMp4Encoder *)handle;
        if (!enc.sessionStarted || enc.writer.status != AVAssetWriterStatusWriting) return 0;
        if (!enc.audioInput.isReadyForMoreMediaData) return 0;

        size_t byteSize = (size_t)frame_count * 2 * sizeof(float);
        CMBlockBufferRef blockBuf = NULL;
        OSStatus st = CMBlockBufferCreateWithMemoryBlock(
            kCFAllocatorDefault,
            NULL,
            byteSize,
            kCFAllocatorDefault,
            NULL,
            0,
            byteSize,
            0,
            &blockBuf
        );
        if (st != kCMBlockBufferNoErr || !blockBuf) return -1;

        st = CMBlockBufferReplaceDataBytes(interleaved_stereo, blockBuf, 0, byteSize);
        if (st != kCMBlockBufferNoErr) {
            CFRelease(blockBuf);
            return -2;
        }

        CMSampleTimingInfo timing;
        timing.duration = CMTimeMake(1, 48000);
        timing.presentationTimeStamp = CMTimeMake(enc.audioSampleOffset, 48000);
        timing.decodeTimeStamp = kCMTimeInvalid;

        CMSampleBufferRef sampleBuf = NULL;
        st = CMSampleBufferCreate(
            kCFAllocatorDefault,
            blockBuf,
            true,
            NULL,
            NULL,
            enc.audioFormatDesc,
            (CMItemCount)frame_count,
            1,
            &timing,
            0,
            NULL,
            &sampleBuf
        );
        CFRelease(blockBuf);
        if (st != noErr || !sampleBuf) return -3;

        BOOL ok = [enc.audioInput appendSampleBuffer:sampleBuf];
        CFRelease(sampleBuf);
        if (ok) {
            enc.audioSampleOffset += (int64_t)frame_count;
            return 1;
        }
        return -4;
    }
}

int32_t recordit_encoder_finish(void *handle) {
    if (!handle) return -1;
    @autoreleasepool {
        RecorditMp4Encoder *enc = (__bridge_transfer RecorditMp4Encoder *)handle;
        if (!enc.sessionStarted) {
            [enc.writer cancelWriting];
            return 0;
        }
        [enc.videoInput markAsFinished];
        [enc.audioInput markAsFinished];

        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        [enc.writer finishWritingWithCompletionHandler:^{
            dispatch_semaphore_signal(sem);
        }];
        dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 10 * NSEC_PER_SEC));
        return (enc.writer.status == AVAssetWriterStatusCompleted) ? 1 : -2;
    }
}

// Instant zero-reencode MP4 trimmer via AVAssetExportSession passthrough.
int32_t recordit_trim_mp4(
    const char *src_path,
    const char *dst_path,
    double start_sec,
    double end_sec
) {
    if (!src_path || !dst_path || end_sec <= start_sec) return -1;
    @autoreleasepool {
        NSURL *srcUrl = [NSURL fileURLWithPath:[NSString stringWithUTF8String:src_path]];
        NSURL *dstUrl = [NSURL fileURLWithPath:[NSString stringWithUTF8String:dst_path]];
        [[NSFileManager defaultManager] removeItemAtURL:dstUrl error:nil];

        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:srcUrl options:nil];
        AVAssetExportSession *session =
            [AVAssetExportSession exportSessionWithAsset:asset
                                              presetName:AVAssetExportPresetPassthrough];
        if (!session) return -2;

        session.outputURL = dstUrl;
        session.outputFileType = AVFileTypeMPEG4;
        session.shouldOptimizeForNetworkUse = YES;

        CMTime start = CMTimeMakeWithSeconds(start_sec, 600);
        CMTime duration = CMTimeMakeWithSeconds(end_sec - start_sec, 600);
        session.timeRange = CMTimeRangeMake(start, duration);

        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        [session exportAsynchronouslyWithCompletionHandler:^{
            dispatch_semaphore_signal(sem);
        }];
        dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 30 * NSEC_PER_SEC));

        return (session.status == AVAssetExportSessionStatusCompleted) ? 1 : -3;
    }
}
