#import <AppKit/AppKit.h>
#import <AVFoundation/AVFoundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreImage/CoreImage.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>

static const NSUInteger kMaxThumbCacheEntries = 160;

@interface AVPWrapper : NSObject
@property(nonatomic, strong) AVPlayer *player;
@property(nonatomic, strong) AVPlayerItem *item;
@property(nonatomic, strong) AVPlayerItemVideoOutput *videoOutput;
@property(nonatomic, assign) CVPixelBufferRef lastFrame;
@property(nonatomic, assign) double cachedDuration;
@property(nonatomic, assign) float desiredRate;
@property(nonatomic, assign) BOOL isPlaying;
@property(nonatomic, assign) BOOL didReachEnd;
@property(nonatomic, assign) BOOL isSeekingToPlay;
@property(nonatomic, assign) uint64_t seekPlayToken;
@property(nonatomic, strong) id endObserver;

// Timeline hover thumbnail preview state
@property(nonatomic, strong) AVAssetImageGenerator *thumbGen;
@property(nonatomic, strong) CIContext *ciContext;
@property(nonatomic, strong) dispatch_queue_t thumbQueue;
@property(nonatomic, strong) NSMutableDictionary<NSNumber *, id> *thumbCache;
@property(nonatomic, strong) NSMutableArray<NSNumber *> *thumbCacheOrder;
@property(nonatomic, assign) CVPixelBufferRef previewFrame;
@property(nonatomic, assign) int64_t lastRequestedBucket;
@property(nonatomic, assign) uint64_t previewToken;
@property(nonatomic, assign) BOOL destroyed;
@end

@implementation AVPWrapper
- (void)dealloc {
    if (_endObserver) {
        [[NSNotificationCenter defaultCenter] removeObserver:_endObserver];
        _endObserver = nil;
    }
    if (_lastFrame) {
        CVPixelBufferRelease(_lastFrame);
        _lastFrame = NULL;
    }
    if (_previewFrame) {
        CVPixelBufferRelease(_previewFrame);
        _previewFrame = NULL;
    }
}
@end

static CVPixelBufferRef create_nv12_pixel_buffer_from_cgimage(CGImageRef cgImg, CIContext *ciCtx);

double avp_duration(void *handle);
double avp_current_time(void *handle);
bool avp_is_at_end(void *handle);
void avp_replay(void *handle);
void avp_replay_with_rate(void *handle, float rate);

static CVPixelBufferRef create_nv12_pixel_buffer_from_cgimage(CGImageRef cgImg, CIContext *ciCtx) {
    if (!cgImg || !ciCtx) return NULL;
    size_t w = CGImageGetWidth(cgImg) & ~(size_t)1;
    size_t h = CGImageGetHeight(cgImg) & ~(size_t)1;
    if (w < 2 || h < 2) return NULL;

    NSDictionary *attrs = @{
        (id)kCVPixelBufferMetalCompatibilityKey : @YES,
        (id)kCVPixelBufferIOSurfacePropertiesKey : @{},
    };
    CVPixelBufferRef pb = NULL;
    CVReturn status = CVPixelBufferCreate(
        kCFAllocatorDefault,
        w,
        h,
        kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
        (__bridge CFDictionaryRef)attrs,
        &pb
    );
    if (status != kCVReturnSuccess || !pb) {
        return NULL;
    }

    CIImage *ciImg = [CIImage imageWithCGImage:cgImg];
    [ciCtx render:ciImg toCVPixelBuffer:pb];
    return pb;
}

void *avp_create(const char *path) {
    @autoreleasepool {
        if (!path) return NULL;
        NSString *nsPath = [NSString stringWithUTF8String:path];
        NSURL *url = [NSURL fileURLWithPath:nsPath];
        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:url options:nil];

        AVPlayerItem *item = [AVPlayerItem playerItemWithAsset:asset];
        item.audioTimePitchAlgorithm = AVAudioTimePitchAlgorithmTimeDomain;

        // GPUI's macOS Metal surface shader specifically requires 420YpCbCr8BiPlanarFullRange
        NSDictionary *pixelAttrs = @{
            (id)kCVPixelBufferPixelFormatTypeKey : @(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange),
            (id)kCVPixelBufferMetalCompatibilityKey : @YES,
        };
        AVPlayerItemVideoOutput *output =
            [[AVPlayerItemVideoOutput alloc] initWithPixelBufferAttributes:pixelAttrs];
        output.suppressesPlayerRendering = YES;
        [item addOutput:output];

        AVPlayer *player = [AVPlayer playerWithPlayerItem:item];
        player.actionAtItemEnd = AVPlayerActionAtItemEndPause;

        AVAssetImageGenerator *thumbGen = [AVAssetImageGenerator assetImageGeneratorWithAsset:asset];
        thumbGen.appliesPreferredTrackTransform = YES;
        thumbGen.maximumSize = CGSizeMake(448, 252);
        thumbGen.requestedTimeToleranceBefore = CMTimeMakeWithSeconds(0.45, 600);
        thumbGen.requestedTimeToleranceAfter = CMTimeMakeWithSeconds(0.45, 600);

        AVPWrapper *wrap = [[AVPWrapper alloc] init];
        wrap.player = player;
        wrap.item = item;
        wrap.videoOutput = output;
        wrap.lastFrame = NULL;
        wrap.desiredRate = 1.0f;
        wrap.isPlaying = NO;
        wrap.didReachEnd = NO;
        wrap.isSeekingToPlay = NO;
        wrap.seekPlayToken = 0;

        __weak AVPWrapper *weakWrap = wrap;
        wrap.endObserver = [[NSNotificationCenter defaultCenter]
            addObserverForName:AVPlayerItemDidPlayToEndTimeNotification
                        object:item
                         queue:[NSOperationQueue mainQueue]
                    usingBlock:^(NSNotification *note) {
                        (void)note;
                        AVPWrapper *strongWrap = weakWrap;
                        if (!strongWrap || strongWrap.destroyed) return;
                        if (strongWrap.isSeekingToPlay) return;
                        strongWrap.didReachEnd = YES;
                        strongWrap.isPlaying = NO;
                    }];

        wrap.thumbGen = thumbGen;
        wrap.ciContext = [CIContext contextWithOptions:@{
            kCIContextUseSoftwareRenderer : @NO,
            kCIContextCacheIntermediates : @NO,
        }];
        wrap.thumbQueue = dispatch_queue_create("com.bwh.review.thumb", DISPATCH_QUEUE_SERIAL);
        wrap.thumbCache = [NSMutableDictionary dictionaryWithCapacity:kMaxThumbCacheEntries];
        wrap.thumbCacheOrder = [NSMutableArray arrayWithCapacity:kMaxThumbCacheEntries];
        wrap.previewFrame = NULL;
        wrap.lastRequestedBucket = INT64_MIN;
        wrap.previewToken = 0;
        wrap.destroyed = NO;

        CMTime dur = asset.duration;
        if (CMTIME_IS_NUMERIC(dur)) {
            wrap.cachedDuration = CMTimeGetSeconds(dur);
        } else {
            wrap.cachedDuration = 0.0;
        }

        // Prime first frame at t=0
        [player seekToTime:kCMTimeZero toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero];

        return (__bridge_retained void *)wrap;
    }
}

void avp_destroy(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        AVPWrapper *wrap = (__bridge_transfer AVPWrapper *)handle;
        @synchronized(wrap) {
            wrap.destroyed = YES;
            wrap.seekPlayToken += 1;
            wrap.isSeekingToPlay = NO;
            wrap.previewToken += 1;
            if (wrap.previewFrame) {
                CVPixelBufferRelease(wrap.previewFrame);
                wrap.previewFrame = NULL;
            }
            [wrap.thumbCache removeAllObjects];
            [wrap.thumbCacheOrder removeAllObjects];
        }
        if (wrap.endObserver) {
            [[NSNotificationCenter defaultCenter] removeObserver:wrap.endObserver];
            wrap.endObserver = nil;
        }
        [wrap.thumbGen cancelAllCGImageGeneration];
        [wrap.player pause];
        if (wrap.lastFrame) {
            CVPixelBufferRelease(wrap.lastFrame);
            wrap.lastFrame = NULL;
        }
        wrap.thumbGen = nil;
        wrap.ciContext = nil;
        wrap.player = nil;
        wrap.item = nil;
        wrap.videoOutput = nil;
    }
}

void avp_replay_with_rate(void *handle, float rate) {
    if (!handle) return;
    @autoreleasepool {
        AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
        if (rate < 0.25f) rate = 0.25f;
        if (rate > 4.0f) rate = 4.0f;
        wrap.desiredRate = rate;
        wrap.didReachEnd = NO;
        wrap.isPlaying = YES;
        wrap.isSeekingToPlay = YES;
        wrap.seekPlayToken += 1;
        uint64_t token = wrap.seekPlayToken;
        [wrap.player seekToTime:kCMTimeZero
                toleranceBefore:kCMTimeZero
                 toleranceAfter:kCMTimeZero
              completionHandler:^(BOOL finished) {
                  dispatch_async(dispatch_get_main_queue(), ^{
                      if (wrap.destroyed || wrap.seekPlayToken != token) {
                          return;
                      }
                      wrap.isSeekingToPlay = NO;
                      if (finished && wrap.isPlaying) {
                          wrap.player.rate = wrap.desiredRate;
                      } else {
                          wrap.isPlaying = NO;
                      }
                  });
              }];
    }
}

void avp_replay(void *handle) {
    if (!handle) return;
    AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
    avp_replay_with_rate(handle, wrap.desiredRate);
}

void avp_play(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
        if (avp_is_at_end(handle)) {
            avp_replay(handle);
            return;
        }
        wrap.didReachEnd = NO;
        wrap.isPlaying = YES;
        wrap.player.rate = wrap.desiredRate;
    }
}

void avp_pause(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
        wrap.seekPlayToken += 1;
        wrap.isSeekingToPlay = NO;
        wrap.isPlaying = NO;
        [wrap.player pause];
    }
}

bool avp_is_playing(void *handle) {
    if (!handle) return false;
    AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
    if (wrap.isSeekingToPlay && wrap.isPlaying) {
        return true;
    }
    return fabsf(wrap.player.rate) > 0.001f;
}

bool avp_is_at_end(void *handle) {
    if (!handle) return false;
    AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
    if (wrap.isSeekingToPlay || fabsf(wrap.player.rate) > 0.001f) {
        return false;
    }
    if (wrap.didReachEnd) {
        return true;
    }
    double dur = avp_duration(handle);
    if (dur > 0.1) {
        double cur = avp_current_time(handle);
        if (cur >= dur - 0.015) {
            return true;
        }
    }
    return false;
}

float avp_current_rate(void *handle) {
    if (!handle) return 0.0f;
    AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
    if (wrap.isSeekingToPlay && wrap.isPlaying) {
        return wrap.desiredRate;
    }
    return wrap.player.rate;
}

void avp_set_rate(void *handle, float rate) {
    if (!handle) return;
    @autoreleasepool {
        AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
        if (rate < 0.25f) rate = 0.25f;
        if (rate > 4.0f) rate = 4.0f;
        wrap.desiredRate = rate;
        if (fabsf(wrap.player.rate) > 0.001f) {
            wrap.player.rate = rate;
        }
    }
}

bool avp_shuttle(void *handle, float rate) {
    if (!handle) return false;
    @autoreleasepool {
        AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
        if (rate < 0.0f) {
            if (!wrap.item.canPlayReverse && !wrap.item.canPlayFastReverse) {
                return false;
            }
            if (rate < -4.0f) rate = -4.0f;
            wrap.seekPlayToken += 1;
            wrap.isSeekingToPlay = NO;
            wrap.didReachEnd = NO;
            wrap.isPlaying = YES;
            wrap.player.rate = rate;
            return true;
        }
        if (rate < 0.25f) rate = 0.25f;
        if (rate > 4.0f) rate = 4.0f;
        if (avp_is_at_end(handle)) {
            avp_replay_with_rate(handle, rate);
            return true;
        }
        wrap.didReachEnd = NO;
        wrap.desiredRate = rate;
        wrap.isPlaying = YES;
        wrap.player.rate = rate;
        return true;
    }
}

void avp_seek(void *handle, double seconds) {
    if (!handle) return;
    @autoreleasepool {
        AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
        if (seconds < 0.0) seconds = 0.0;
        double dur = avp_duration(handle);
        if (dur > 0.0 && seconds > dur) {
            seconds = dur;
        }
        wrap.seekPlayToken += 1;
        wrap.isSeekingToPlay = NO;
        if (dur > 0.1 && seconds >= dur - 0.015) {
            wrap.didReachEnd = YES;
            if (wrap.player.rate > 0.0f) {
                wrap.isPlaying = NO;
                [wrap.player pause];
            }
        } else {
            wrap.didReachEnd = NO;
        }
        CMTime target = CMTimeMakeWithSeconds(seconds, 600);
        [wrap.player seekToTime:target
                toleranceBefore:kCMTimeZero
                 toleranceAfter:kCMTimeZero];
    }
}

// Seek without losing playback, even if an earlier seek in the same scrub hit the end.
void avp_seek_and_play(void *handle, double seconds) {
    if (!handle) return;
    @autoreleasepool {
        AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
        avp_seek(handle, seconds);
        if (wrap.didReachEnd) return;
        wrap.isPlaying = YES;
        if (fabsf(wrap.player.rate) <= 0.001f) {
            wrap.player.rate = wrap.desiredRate;
        }
    }
}

double avp_duration(void *handle) {
    if (!handle) return 0.0;
    AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
    if (wrap.cachedDuration <= 0.0) {
        CMTime dur = wrap.item.duration;
        if (CMTIME_IS_NUMERIC(dur)) {
            wrap.cachedDuration = CMTimeGetSeconds(dur);
        }
    }
    return wrap.cachedDuration;
}

double avp_current_time(void *handle) {
    if (!handle) return 0.0;
    AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
    if (wrap.isSeekingToPlay) {
        return 0.0;
    }
    CMTime t = [wrap.player currentTime];
    if (CMTIME_IS_NUMERIC(t)) {
        double sec = CMTimeGetSeconds(t);
        return sec < 0.0 ? 0.0 : sec;
    }
    return 0.0;
}

// Returns a +1 retained CVPixelBufferRef (caller must release via CFRetained::from_raw) or NULL
void *avp_copy_current_frame(void *handle) {
    if (!handle) return NULL;
    @autoreleasepool {
        AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
        CMTime itemTime = [wrap.item currentTime];
        if (!CMTIME_IS_NUMERIC(itemTime)) {
            itemTime = kCMTimeZero;
        }
        if ([wrap.videoOutput hasNewPixelBufferForItemTime:itemTime]) {
            CVPixelBufferRef buf = [wrap.videoOutput copyPixelBufferForItemTime:itemTime
                                                             itemTimeForDisplay:NULL];
            if (buf) {
                if (wrap.lastFrame) {
                    CVPixelBufferRelease(wrap.lastFrame);
                }
                wrap.lastFrame = buf;
            }
        }
        if (wrap.lastFrame) {
            CVPixelBufferRetain(wrap.lastFrame);
            return (void *)wrap.lastFrame;
        }
        return NULL;
    }
}

void avp_request_preview(void *handle, double seconds) {
    if (!handle) return;
    @autoreleasepool {
        AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
        if (seconds < 0.0) seconds = 0.0;
        if (wrap.cachedDuration > 0.0 && seconds > wrap.cachedDuration) {
            seconds = wrap.cachedDuration;
        }
        // Quantize to 0.5s buckets for instant LRU cache hits when scrubbing back and forth
        int64_t bucket = (int64_t)llround(seconds * 2.0);
        NSNumber *key = @(bucket);

        uint64_t token = 0;
        @synchronized(wrap) {
            if (wrap.destroyed) return;
            if (bucket == wrap.lastRequestedBucket && wrap.previewFrame != NULL) {
                return;
            }
            wrap.lastRequestedBucket = bucket;

            id cachedObj = wrap.thumbCache[key];
            if (cachedObj) {
                CVPixelBufferRef cached = (__bridge CVPixelBufferRef)cachedObj;
                if (wrap.previewFrame != cached) {
                    if (wrap.previewFrame) CVPixelBufferRelease(wrap.previewFrame);
                    CVPixelBufferRetain(cached);
                    wrap.previewFrame = cached;
                }
                return;
            }
            wrap.previewToken += 1;
            token = wrap.previewToken;
        }

        double quantizedSec = (double)bucket * 0.5;
        dispatch_async(wrap.thumbQueue, ^{
            @autoreleasepool {
                AVAssetImageGenerator *gen = nil;
                CIContext *ciCtx = nil;
                @synchronized(wrap) {
                    if (wrap.destroyed || wrap.previewToken != token) {
                        return;
                    }
                    gen = wrap.thumbGen;
                    ciCtx = wrap.ciContext;
                }
                if (!gen || !ciCtx) return;

                CMTime target = CMTimeMakeWithSeconds(quantizedSec, 600);
                dispatch_semaphore_t sem = dispatch_semaphore_create(0);
                __block CGImageRef cgImg = NULL;
                [gen generateCGImageAsynchronouslyForTime:target
                                        completionHandler:^(CGImageRef image, CMTime actualTime, NSError *error) {
                    (void)actualTime;
                    (void)error;
                    if (image) {
                        cgImg = CGImageRetain(image);
                    }
                    dispatch_semaphore_signal(sem);
                }];
                dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(2 * NSEC_PER_SEC)));
                if (!cgImg) return;

                CVPixelBufferRef pb = create_nv12_pixel_buffer_from_cgimage(cgImg, ciCtx);
                CGImageRelease(cgImg);
                if (!pb) return;

                @synchronized(wrap) {
                    if (!wrap.destroyed) {
                        // Store in bounded LRU cache
                        wrap.thumbCache[key] = (__bridge id)pb;
                        [wrap.thumbCacheOrder removeObject:key];
                        [wrap.thumbCacheOrder addObject:key];
                        while (wrap.thumbCacheOrder.count > kMaxThumbCacheEntries) {
                            NSNumber *oldest = wrap.thumbCacheOrder.firstObject;
                            [wrap.thumbCacheOrder removeObjectAtIndex:0];
                            [wrap.thumbCache removeObjectForKey:oldest];
                        }
                        // Only update displayed preview if this is still the latest (or no preview exists yet)
                        if (wrap.previewToken == token || wrap.previewFrame == NULL) {
                            if (wrap.previewFrame) CVPixelBufferRelease(wrap.previewFrame);
                            CVPixelBufferRetain(pb);
                            wrap.previewFrame = pb;
                        }
                    }
                }
                CVPixelBufferRelease(pb);
            }
        });
    }
}

void *avp_copy_preview_frame(void *handle) {
    if (!handle) return NULL;
    AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
    @synchronized(wrap) {
        if (wrap.previewFrame) {
            CVPixelBufferRetain(wrap.previewFrame);
            return (void *)wrap.previewFrame;
        }
    }
    return NULL;
}

static NSData *read_clipboard_image_data(void) {
    NSPasteboard *pb = [NSPasteboard generalPasteboard];
    NSArray<NSPasteboardType> *imageTypes = @[
        NSPasteboardTypePNG,
        NSPasteboardTypeTIFF,
        @"public.jpeg",
    ];
    NSPasteboardType best = [pb availableTypeFromArray:imageTypes];
    if (!best) return nil;
    return [pb dataForType:best];
}

bool avp_has_clipboard_image(void) {
    @autoreleasepool {
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        NSArray<NSPasteboardType> *imageTypes = @[
            NSPasteboardTypePNG,
            NSPasteboardTypeTIFF,
            @"public.jpeg",
        ];
        return [pb availableTypeFromArray:imageTypes] != nil;
    }
}

bool avp_save_clipboard_image(const char *dest_png_path) {
    if (!dest_png_path) return false;
    @autoreleasepool {
        NSData *raw = read_clipboard_image_data();
        if (!raw || raw.length == 0) return false;

        NSBitmapImageRep *rep = [NSBitmapImageRep imageRepWithData:raw];
        if (!rep) {
            NSImage *img = [[NSImage alloc] initWithData:raw];
            if (!img) return false;
            NSData *tiff = [img TIFFRepresentation];
            if (!tiff) return false;
            rep = [NSBitmapImageRep imageRepWithData:tiff];
        }
        if (!rep) return false;

        NSData *png = [rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
        if (!png || png.length == 0) return false;

        NSString *nsPath = [NSString stringWithUTF8String:dest_png_path];
        return [png writeToFile:nsPath atomically:YES];
    }
}

bool avp_prefers_reduced_motion(void) {
    @autoreleasepool {
        return [[NSWorkspace sharedWorkspace] accessibilityDisplayShouldReduceMotion];
    }
}
