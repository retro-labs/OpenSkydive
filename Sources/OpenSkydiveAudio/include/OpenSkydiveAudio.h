// SPDX-License-Identifier: GPL-3.0-only

#import <AVFAudio/AVFAudio.h>

NS_ASSUME_NONNULL_BEGIN

/// On success, the caller owns one running engine and its input tap.
@interface OSDMicrophone : NSObject
+ (BOOL)startEngine:(AVAudioEngine *)engine
                tap:(AVAudioNodeTapBlock)tap
              error:(NSError **)error;
@end

NS_ASSUME_NONNULL_END
