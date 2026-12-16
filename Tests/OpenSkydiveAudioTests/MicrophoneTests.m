// SPDX-License-Identifier: GPL-3.0-only

#import <XCTest/XCTest.h>
#import "OpenSkydiveAudio.h"

// Stand in for the engine and its input node without touching the system microphone.
@interface AudioFixture : NSObject
@property BOOL hasInput, throwOnTap, failStart, installed;
@property NSUInteger attempts, removals;
@end

@implementation AudioFixture
- (id)inputNode { return self; }
- (AVAudioFormat *)inputFormatForBus:(AVAudioNodeBus)bus {
    return self.hasInput ? [[AVAudioFormat alloc] initStandardFormatWithSampleRate:48000 channels:1]
                         : [AVAudioFormat new];
}
- (AVAudioFormat *)outputFormatForBus:(AVAudioNodeBus)bus {
    return [[AVAudioFormat alloc] initStandardFormatWithSampleRate:44100 channels:2];
}
- (void)installTapOnBus:(AVAudioNodeBus)bus bufferSize:(AVAudioFrameCount)size
                 format:(AVAudioFormat *)format block:(AVAudioNodeTapBlock)block {
    self.attempts++;
    if (self.throwOnTap) {
        [NSException raise:@"com.apple.coreaudio.avfaudio" format:@"input hw format invalid"];
    }
    self.installed = YES;
}
- (BOOL)installTapOnBus:(AVAudioNodeBus)bus bufferSize:(AVAudioFrameCount)size
                 format:(AVAudioFormat *)format error:(NSError **)error block:(AVAudioNodeTapBlock)block {
    [self installTapOnBus:bus bufferSize:size format:format block:block];
    return YES;
}
- (void)removeTapOnBus:(AVAudioNodeBus)bus { self.removals++; self.installed = NO; }
- (void)prepare {}
- (BOOL)startAndReturnError:(NSError **)error {
    if (!self.failStart) return YES;
    *error = [NSError errorWithDomain:@"test" code:1 userInfo:nil];
    return NO;
}
- (void)stop {}
- (BOOL)start:(NSError **)error {
    return [OSDMicrophone startEngine:(id)self tap:^(AVAudioPCMBuffer *b, AVAudioTime *t) {} error:error];
}
@end

@interface MicrophoneTests : XCTestCase
@end

@implementation MicrophoneTests
- (void)testStereoOutputWithNoHardwareInputDoesNotInstallATap {
    AudioFixture *audio = [AudioFixture new];
    NSError *error = nil;
    XCTAssertFalse([audio start:&error]);
    XCTAssertNotNil(error);
    XCTAssertEqual(audio.attempts, 0u);
    XCTAssertEqual(audio.removals, 0u);
}

- (void)testDeviceLossDuringTapInstallReturnsAnError {
    AudioFixture *audio = [AudioFixture new];
    audio.hasInput = YES;
    audio.throwOnTap = YES;
    NSError *error = nil;
    XCTAssertFalse([audio start:&error]);
    XCTAssertEqualObjects(error.domain, @"OpenSkydive.Audio");
    XCTAssertEqual(audio.removals, 0u);
}

- (void)testFailedStartRemovesExactlyOneTapAndCanRetry {
    AudioFixture *audio = [AudioFixture new];
    audio.hasInput = YES;
    audio.failStart = YES;
    NSError *error = nil;
    XCTAssertFalse([audio start:&error]);
    XCTAssertEqualObjects(error.domain, @"test");
    XCTAssertFalse(audio.installed);
    audio.failStart = NO;
    XCTAssertTrue([audio start:&error]);
    XCTAssertTrue(audio.installed);
    XCTAssertEqual(audio.removals, 1u);
}
@end
