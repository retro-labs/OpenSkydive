// SPDX-License-Identifier: GPL-3.0-only

#import "OpenSkydiveAudio.h"

static NSError *inputError(NSString *message) {
    return [NSError errorWithDomain:@"OpenSkydive.Audio" code:1
                           userInfo:@{NSLocalizedDescriptionKey: message}];
}

@implementation OSDMicrophone

+ (BOOL)startEngine:(AVAudioEngine *)engine
                tap:(AVAudioNodeTapBlock)tap
              error:(NSError **)error {
    // A route can disappear after preflight. AVFAudio can raise NSException even
    // during setup. Keep that unwind entirely outside the calling Swift task.
    AVAudioInputNode *node = nil;
    BOOL installed = NO;
    BOOL running = NO;
    @try {
        node = engine.inputNode;
        // The output bus can report 44.1 kHz stereo even with no input device.
        AVAudioFormat *input = [node inputFormatForBus:0];
        if (!input.channelCount || !isfinite(input.sampleRate) || input.sampleRate <= 0) {
            if (error) *error = inputError(@"声音输入不可用，请在系统设置中选择麦克风后重试");
            return NO;
        }
        // Leave the format unset so AVFAudio uses the current input route.
#if defined(__MAC_27_0) && __MAC_OS_X_VERSION_MAX_ALLOWED >= __MAC_27_0
        if (@available(macOS 27.0, *)) {
            installed = [node installTapOnBus:0 bufferSize:1024 format:nil error:error block:tap];
            if (!installed) return NO;
        } else
#endif
        {
            [node installTapOnBus:0 bufferSize:1024 format:nil block:tap];
            installed = YES;
        }
        [engine prepare];
        running = [engine startAndReturnError:error];
    } @catch (NSException *exception) {
        if (error) *error = inputError(@"无法启动麦克风，请检查系统声音输入后重试");
    } @finally {
        if (installed && !running) {
            [node removeTapOnBus:0];
            [engine stop];
        }
    }
    return running;
}

@end
