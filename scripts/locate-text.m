// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

// Locate a visible GPU-rendered task title in a simulator screenshot.
#import <Foundation/Foundation.h>
#import <Vision/Vision.h>
int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc != 3) return 2;
        NSString *label = [NSString stringWithUTF8String:argv[2]];
        VNRecognizeTextRequest *read = [VNRecognizeTextRequest new];
        VNImageRequestHandler *image = [[VNImageRequestHandler alloc] initWithURL:[NSURL fileURLWithPath:[NSString stringWithUTF8String:argv[1]]] options:@{}];
        if (![image performRequests:@[read] error:NULL]) return 2;
        for (VNRecognizedTextObservation *row in read.results) {
            NSString *text = [row topCandidates:1].firstObject.string;
            if ([text localizedCaseInsensitiveContainsString:label]) {
                CGRect r = row.boundingBox;
                printf("%.0f %.0f\n",10000 * CGRectGetMidX(r),10000 * (1 - CGRectGetMidY(r)));
                return 0;
            }
        }
        return 1;
    }
}
