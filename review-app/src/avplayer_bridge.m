#import <AVFoundation/AVFoundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>
#include <stdbool.h>
#include <stdint.h>

@interface AVPWrapper : NSObject
@property(nonatomic, strong) AVPlayer *player;
@property(nonatomic, strong) AVPlayerItem *item;
@property(nonatomic, strong) AVPlayerItemVideoOutput *videoOutput;
@property(nonatomic, assign) CVPixelBufferRef lastFrame;
@property(nonatomic, assign) double cachedDuration;
@property(nonatomic, assign) float desiredRate;
@property(nonatomic, assign) BOOL isPlaying;
@end

@implementation AVPWrapper
- (void)dealloc {
    if (_lastFrame) {
        CVPixelBufferRelease(_lastFrame);
        _lastFrame = NULL;
    }
}
@end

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

        AVPWrapper *wrap = [[AVPWrapper alloc] init];
        wrap.player = player;
        wrap.item = item;
        wrap.videoOutput = output;
        wrap.lastFrame = NULL;
        wrap.desiredRate = 1.0f;
        wrap.isPlaying = NO;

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
        [wrap.player pause];
        if (wrap.lastFrame) {
            CVPixelBufferRelease(wrap.lastFrame);
            wrap.lastFrame = NULL;
        }
        wrap.player = nil;
        wrap.item = nil;
        wrap.videoOutput = nil;
    }
}

void avp_play(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
        wrap.isPlaying = YES;
        wrap.player.rate = wrap.desiredRate;
    }
}

void avp_pause(void *handle) {
    if (!handle) return;
    @autoreleasepool {
        AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
        wrap.isPlaying = NO;
        [wrap.player pause];
    }
}

bool avp_is_playing(void *handle) {
    if (!handle) return false;
    AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
    return fabsf(wrap.player.rate) > 0.001f;
}

float avp_current_rate(void *handle) {
    if (!handle) return 0.0f;
    AVPWrapper *wrap = (__bridge AVPWrapper *)handle;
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
            wrap.isPlaying = YES;
            wrap.player.rate = rate;
            return true;
        }
        if (rate < 0.25f) rate = 0.25f;
        if (rate > 4.0f) rate = 4.0f;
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
        if (wrap.cachedDuration > 0.0 && seconds > wrap.cachedDuration) {
            seconds = wrap.cachedDuration;
        }
        CMTime target = CMTimeMakeWithSeconds(seconds, 600);
        [wrap.player seekToTime:target
                toleranceBefore:kCMTimeZero
                 toleranceAfter:kCMTimeZero];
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
                wrap.lastFrame = buf; // owns the +1 from copyPixelBufferForItemTime
            }
        }
        if (wrap.lastFrame) {
            CVPixelBufferRetain(wrap.lastFrame);
            return (void *)wrap.lastFrame;
        }
        return NULL;
    }
}
