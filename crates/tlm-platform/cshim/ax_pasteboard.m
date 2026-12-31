#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#include <mach/mach_time.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static const int64_t TLM_EVENT_MARKER = 0x544C4D;

void tlm_run_on_main_if_app_running(dispatch_block_t block); // platform_macos.m

static char *tlm_ax_dup(NSString *str) {
    if (!str) return NULL;
    const char *utf8 = [str UTF8String];
    return utf8 ? strdup(utf8) : NULL;
}

static char *tlm_ax_json(id obj) {
    if (!obj || ![NSJSONSerialization isValidJSONObject:obj]) return NULL;
    NSData *data = [NSJSONSerialization dataWithJSONObject:obj options:0 error:nil];
    if (!data) return NULL;
    NSString *s = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    return tlm_ax_dup(s);
}

static double tlm_now_secs(void) {
    static mach_timebase_info_data_t info = {0, 0};
    if (info.denom == 0) mach_timebase_info(&info);
    uint64_t t = mach_absolute_time();
    return ((double)t * (double)info.numer / (double)info.denom) / 1e9;
}

bool tlm_ax_is_trusted(void) {
    return AXIsProcessTrusted();
}

void tlm_ax_prompt_trusted(void) {
    @autoreleasepool {
        NSDictionary *opts = @{@"AXTrustedCheckOptionPrompt": @YES};
        AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)opts);
    }
}

static bool tlm_ax_arm(AXUIElementRef el, double deadline) {
    if (deadline <= 0) {
        AXUIElementSetMessagingTimeout(el, 0.2f);
        return true;
    }
    double rem = deadline - tlm_now_secs();
    if (rem <= 0.005) return false;
    float timeout = (float)(rem < 0.2 ? (rem > 0.02 ? rem : 0.02) : 0.2);
    AXUIElementSetMessagingTimeout(el, timeout);
    return true;
}

static AXError tlm_ax_copy_attr(AXUIElementRef el, CFStringRef attr, double deadline, CFTypeRef *outVal) {
    *outVal = NULL;
    if (deadline > 0 && !tlm_ax_arm(el, deadline)) {
        return kAXErrorCannotComplete;
    }
    return AXUIElementCopyAttributeValue(el, attr, outVal);
}

static AXUIElementRef tlm_ax_as_element_retained(CFTypeRef val, double deadline) {
    if (!val || CFGetTypeID(val) != AXUIElementGetTypeID()) return NULL;
    AXUIElementRef el = (AXUIElementRef)val;
    if (!tlm_ax_arm(el, deadline)) return NULL;
    return (AXUIElementRef)CFRetain(el);
}

// 0 = nonSecure, 1 = secure, 2 = unknown
static int tlm_ax_classify_security(AXUIElementRef el, double deadline) {
    CFTypeRef val = NULL;
    AXError err = tlm_ax_copy_attr(el, kAXSubroleAttribute, deadline, &val);
    int result = 2;
    if (err == kAXErrorSuccess) {
        if (val && CFGetTypeID(val) == CFStringGetTypeID() &&
            CFStringCompare((CFStringRef)val, CFSTR("AXSecureTextField"), 0) == kCFCompareEqualTo) {
            result = 1;
        } else {
            result = 0;
        }
    } else if (err == kAXErrorAttributeUnsupported || err == kAXErrorNoValue) {
        result = 0;
    }
    if (val) CFRelease(val);
    return result;
}

int32_t tlm_ax_focused_pid(int32_t *out_ax_err) {
    @autoreleasepool {
        AXUIElementRef sys = AXUIElementCreateSystemWide();
        CFTypeRef val = NULL;
        AXError err = AXUIElementCopyAttributeValue(sys, kAXFocusedApplicationAttribute, &val);
        CFRelease(sys);
        if (out_ax_err) *out_ax_err = (int32_t)err;
        if (err == kAXErrorSuccess && val) {
            if (CFGetTypeID(val) == AXUIElementGetTypeID()) {
                AXUIElementRef app = (AXUIElementRef)val;
                AXUIElementSetMessagingTimeout(app, 0.2f);
                pid_t pid = 0;
                if (AXUIElementGetPid(app, &pid) == kAXErrorSuccess && pid > 0) {
                    CFRelease(val);
                    return (int32_t)pid;
                }
            }
            CFRelease(val);
        }
        NSRunningApplication *front = [[NSWorkspace sharedWorkspace] frontmostApplication];
        return front ? (int32_t)[front processIdentifier] : -1;
    }
}

char *tlm_app_bundle_id_for_pid(int32_t pid) {
    if (pid <= 0) return NULL;
    @autoreleasepool {
        NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:(pid_t)pid];
        return tlm_ax_dup([app bundleIdentifier]);
    }
}

char *tlm_frontmost_app_localized_name(void) {
    @autoreleasepool {
        NSRunningApplication *front = [[NSWorkspace sharedWorkspace] frontmostApplication];
        return tlm_ax_dup([front localizedName]);
    }
}

bool tlm_ax_resolve_destination(int32_t pid, bool *out_is_secure) {
    if (out_is_secure) *out_is_secure = false;
    if (pid <= 0) return false;
    @autoreleasepool {
        AXUIElementRef app = AXUIElementCreateApplication((pid_t)pid);
        AXUIElementSetMessagingTimeout(app, 0.2f);
        CFTypeRef raw = NULL;
        if (tlm_ax_copy_attr(app, kAXFocusedUIElementAttribute, 0, &raw) == kAXErrorSuccess && raw) {
            AXUIElementRef focused = tlm_ax_as_element_retained(raw, 0);
            CFRelease(raw);
            if (focused) {
                int sec = tlm_ax_classify_security(focused, 0);
                CFRelease(focused);
                if (sec == 1) {
                    if (out_is_secure) *out_is_secure = true;
                    CFRelease(app);
                    return false;
                }
            }
        } else if (raw) {
            CFRelease(raw);
        }
        CFRelease(app);
        return true;
    }
}

static bool tlm_ax_selected_range(AXUIElementRef el, double deadline, CFRange *outRange) {
    CFTypeRef raw = NULL;
    if (tlm_ax_copy_attr(el, kAXSelectedTextRangeAttribute, deadline, &raw) != kAXErrorSuccess || !raw) {
        if (raw) CFRelease(raw);
        return false;
    }
    bool ok = false;
    if (CFGetTypeID(raw) == AXValueGetTypeID()) {
        CFRange r = {0, 0};
        if (AXValueGetValue((AXValueRef)raw, kAXValueCFRangeType, &r) && r.location >= 0 && r.length >= 0) {
            *outRange = r;
            ok = true;
        }
    }
    CFRelease(raw);
    return ok;
}

// A range cut at a fixed UTF-16 offset can split an emoji. NSJSONSerialization rejects the
// lone surrogate, which would lose the whole focused-element answer, not just this text.
static NSString *tlm_trim_split_surrogates(NSString *text) {
    NSUInteger start = 0, end = text.length;
    if (end > start && CFStringIsSurrogateLowCharacter([text characterAtIndex:start])) start++;
    if (end > start && CFStringIsSurrogateHighCharacter([text characterAtIndex:end - 1])) end--;
    return [text substringWithRange:NSMakeRange(start, end - start)];
}

static NSString *tlm_ax_string_for_range(AXUIElementRef el, CFRange range, double deadline, AXError *outErr) {
    if (range.location < 0 || range.length < 0) {
        if (outErr) *outErr = kAXErrorIllegalArgument;
        return nil;
    }
    if (!tlm_ax_arm(el, deadline)) {
        if (outErr) *outErr = kAXErrorCannotComplete;
        return nil;
    }
    AXValueRef param = AXValueCreate(kAXValueCFRangeType, &range);
    if (!param) {
        if (outErr) *outErr = kAXErrorFailure;
        return nil;
    }
    CFTypeRef val = NULL;
    AXError err = AXUIElementCopyParameterizedAttributeValue(el, kAXStringForRangeParameterizedAttribute, param, &val);
    CFRelease(param);
    if (outErr) *outErr = err;
    NSString *res = nil;
    if (err == kAXErrorSuccess && val && CFGetTypeID(val) == CFStringGetTypeID()) {
        res = tlm_trim_split_surrogates((__bridge NSString *)val);
    }
    if (val) CFRelease(val);
    return res;
}

static bool tlm_ax_err_unsupported_or_timeout(AXError err) {
    return err == kAXErrorParameterizedAttributeUnsupported || err == kAXErrorAttributeUnsupported ||
           err == kAXErrorCannotComplete || err == kAXErrorAPIDisabled || err == kAXErrorInvalidUIElement;
}

// Queries focused element attributes in raw JSON so `tlm-core` owns all slice/formatting logic!
char *tlm_ax_query_focused_context_json(int32_t pid, double budget_secs, bool include_window_meta) {
    if (pid <= 0) return NULL;
    @autoreleasepool {
        double deadline = tlm_now_secs() + (budget_secs > 0 ? budget_secs : 0.25);
        AXUIElementRef app = AXUIElementCreateApplication((pid_t)pid);
        CFTypeRef rawFocused = NULL;
        AXError focusErr = tlm_ax_copy_attr(app, kAXFocusedUIElementAttribute, deadline, &rawFocused);

        AXUIElementRef verified = NULL;
        bool allowed = true;
        if (focusErr == kAXErrorSuccess) {
            verified = tlm_ax_as_element_retained(rawFocused, deadline);
            if (verified) {
                int sec = tlm_ax_classify_security(verified, deadline);
                if (sec != 0) {
                    CFRelease(verified);
                    verified = NULL;
                    if (sec == 1) allowed = false;
                }
            }
        }
        if (rawFocused) CFRelease(rawFocused);
        if (allowed && !verified && focusErr != kAXErrorAttributeUnsupported && focusErr != kAXErrorNoValue && include_window_meta) {
            allowed = false;
        }
        if (!allowed) {
            CFRelease(app);
            return strdup("{\"rejected\":true}");
        }

        NSMutableDictionary *out = [NSMutableDictionary dictionary];
        out[@"pid"] = @(pid);
        out[@"hasVerifiedFocused"] = (verified != NULL) ? @YES : @NO;

        if (include_window_meta) {
            NSRunningApplication *runApp = [NSRunningApplication runningApplicationWithProcessIdentifier:(pid_t)pid];
            NSString *appName = runApp.localizedName;
            if (appName) out[@"appName"] = appName;

            AXUIElementRef win = NULL;
            CFStringRef winAttrs[] = {kAXFocusedWindowAttribute, kAXMainWindowAttribute};
            for (size_t i = 0; i < 2 && !win; i++) {
                CFTypeRef rawWin = NULL;
                if (tlm_ax_copy_attr(app, winAttrs[i], deadline, &rawWin) == kAXErrorSuccess && rawWin) {
                    win = tlm_ax_as_element_retained(rawWin, deadline);
                    CFRelease(rawWin);
                }
            }
            if (win) {
                CFTypeRef rawTitle = NULL;
                if (tlm_ax_copy_attr(win, kAXTitleAttribute, deadline, &rawTitle) == kAXErrorSuccess && rawTitle) {
                    if (CFGetTypeID(rawTitle) == CFStringGetTypeID()) {
                        out[@"windowTitle"] = [(__bridge NSString *)rawTitle copy];
                    }
                    CFRelease(rawTitle);
                }
                CFRelease(win);
            }
        }

        if (verified) {
            CFTypeRef rawCount = NULL;
            NSInteger knownCount = -1;
            if (tlm_ax_copy_attr(verified, kAXNumberOfCharactersAttribute, deadline, &rawCount) == kAXErrorSuccess && rawCount) {
                if (CFGetTypeID(rawCount) == CFNumberGetTypeID()) {
                    CFNumberGetValue((CFNumberRef)rawCount, kCFNumberNSIntegerType, &knownCount);
                    if (knownCount >= 0) out[@"knownCount"] = @(knownCount);
                }
                CFRelease(rawCount);
            }
            CFRange sel = {0, 0};
            if (tlm_ax_selected_range(verified, deadline, &sel)) {
                out[@"selLocation"] = @(sel.location);
                out[@"selLength"] = @(sel.length);
                NSInteger beforeLimit = include_window_meta ? 180 : 24;
                NSInteger afterLimit = include_window_meta ? 60 : 24;

                if (sel.location > 0) {
                    NSInteger span1 = sel.location < beforeLimit ? sel.location : beforeLimit;
                    AXError e1 = kAXErrorSuccess;
                    NSString *s1 = tlm_ax_string_for_range(verified, CFRangeMake(sel.location - span1, span1), deadline, &e1);
                    if (s1 && s1.length > 0) {
                        out[@"rangedBefore"] = s1;
                    } else if (tlm_ax_err_unsupported_or_timeout(e1)) {
                        out[@"beforeStatus"] = (e1 == kAXErrorCannotComplete) ? @"aborted" : @"unsupported";
                    } else if (sel.location > span1) {
                        NSInteger span2 = sel.location < (beforeLimit + 1) ? sel.location : (beforeLimit + 1);
                        AXError e2 = kAXErrorSuccess;
                        NSString *s2 = tlm_ax_string_for_range(verified, CFRangeMake(sel.location - span2, span2), deadline, &e2);
                        if (s2 && s2.length > 0) {
                            out[@"rangedBefore"] = s2;
                        } else {
                            out[@"beforeStatus"] = (e2 == kAXErrorCannotComplete) ? @"aborted" : @"unsupported";
                        }
                    } else {
                        out[@"beforeStatus"] = @"unsupported";
                    }
                } else {
                    out[@"rangedBefore"] = @"";
                }

                NSInteger afterStart = sel.location + sel.length;
                NSInteger remaining = (knownCount >= 0) ? ((knownCount - afterStart) > 0 ? (knownCount - afterStart) : 0) : -1;
                if (remaining == 0) {
                    out[@"rangedAfter"] = @"";
                } else {
                    NSInteger span = (remaining >= 0 && remaining < afterLimit) ? remaining : afterLimit;
                    AXError ea1 = kAXErrorSuccess;
                    NSString *sa1 = tlm_ax_string_for_range(verified, CFRangeMake(afterStart, span), deadline, &ea1);
                    if (sa1 && (sa1.length > 0 || remaining < 0)) {
                        out[@"rangedAfter"] = sa1;
                    } else if (tlm_ax_err_unsupported_or_timeout(ea1)) {
                        out[@"afterStatus"] = (ea1 == kAXErrorCannotComplete) ? @"aborted" : @"unsupported";
                    } else if (remaining > span) {
                        AXError ea2 = kAXErrorSuccess;
                        NSString *sa2 = tlm_ax_string_for_range(verified, CFRangeMake(afterStart, span + 1), deadline, &ea2);
                        if (sa2) {
                            out[@"rangedAfter"] = sa2;
                        } else {
                            out[@"afterStatus"] = (ea2 == kAXErrorCannotComplete) ? @"aborted" : @"unsupported";
                        }
                    } else {
                        out[@"afterStatus"] = @"unsupported";
                    }
                }
            }
            NSString *rb = out[@"rangedBefore"];
            NSString *ra = out[@"rangedAfter"];
            bool needBoundedValue = (!rb || !ra) || (rb.length == 0 && ra.length == 0 && knownCount != 0);
            if (needBoundedValue && knownCount >= 0 && knownCount <= 32768) {
                CFTypeRef rawVal = NULL;
                if (tlm_ax_copy_attr(verified, kAXValueAttribute, deadline, &rawVal) == kAXErrorSuccess && rawVal) {
                    if (CFGetTypeID(rawVal) == CFStringGetTypeID()) {
                        NSString *valStr = (__bridge NSString *)rawVal;
                        if (valStr.length <= 32768) {
                            out[@"boundedValue"] = [valStr copy];
                        }
                    }
                    CFRelease(rawVal);
                }
            }
            CFRelease(verified);
        }
        CFRelease(app);
        return tlm_ax_json(out);
    }
}

// --- Selection Activity Monitor ---
@interface TlmActivityMonitor : NSObject {
@public
    _Atomic int32_t _reason; // 0=none, 1=keyboard, 2=pointer, 3=application, 4=unspecified
}
@property (nonatomic, strong) id globalMonitor;
@property (nonatomic, strong) id localMonitor;
@property (nonatomic, strong) id workspaceObserver;
@end

@implementation TlmActivityMonitor
- (void)invalidateWith:(int32_t)r {
    int32_t expected = 0;
    __c11_atomic_compare_exchange_strong(&_reason, &expected, r, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST);
}
@end

void *tlm_selection_activity_create(void) {
    TlmActivityMonitor *m = [[TlmActivityMonitor alloc] init];
    __c11_atomic_store(&m->_reason, 0, __ATOMIC_SEQ_CST);
    return (__bridge_retained void *)m;
}

void tlm_selection_activity_start_monitors(void *ptr) {
    if (!ptr) return;
    TlmActivityMonitor *m = (__bridge TlmActivityMonitor *)ptr;
    void (^setup)(void) = ^{
        NSEventMask mask = NSEventMaskKeyDown | NSEventMaskLeftMouseDown | NSEventMaskRightMouseDown | NSEventMaskOtherMouseDown;
        void (^observe)(NSEvent *) = ^(NSEvent *ev) {
            CGEventRef cg = [ev CGEvent];
            if (!cg || CGEventGetIntegerValueField(cg, kCGEventSourceUserData) != TLM_EVENT_MARKER) {
                [m invalidateWith:(ev.type == NSEventTypeKeyDown ? 1 : 2)];
            }
        };
        m.globalMonitor = [NSEvent addGlobalMonitorForEventsMatchingMask:mask handler:observe];
        m.localMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:^NSEvent *(NSEvent *ev) {
            observe(ev);
            return ev;
        }];
        NSNotificationCenter *nc = [[NSWorkspace sharedWorkspace] notificationCenter];
        m.workspaceObserver = [nc addObserverForName:NSWorkspaceDidActivateApplicationNotification
                                              object:nil
                                               queue:[NSOperationQueue mainQueue]
                                          usingBlock:^(NSNotification *note) {
            (void)note;
            [m invalidateWith:3];
        }];
    };
    tlm_run_on_main_if_app_running(setup);
}

void tlm_selection_activity_stop_monitors(void *ptr) {
    if (!ptr) return;
    TlmActivityMonitor *m = (__bridge TlmActivityMonitor *)ptr;
    void (^teardown)(void) = ^{
        if (m.globalMonitor) { [NSEvent removeMonitor:m.globalMonitor]; m.globalMonitor = nil; }
        if (m.localMonitor) { [NSEvent removeMonitor:m.localMonitor]; m.localMonitor = nil; }
        if (m.workspaceObserver) {
            [[[NSWorkspace sharedWorkspace] notificationCenter] removeObserver:m.workspaceObserver];
            m.workspaceObserver = nil;
        }
    };
    // Bridge joins its socket threads on the main thread at quit, so waiting for main here deadlocks.
    if ([NSThread isMainThread] || !(NSApp && [NSApp isRunning])) {
        teardown();
    } else {
        dispatch_async(dispatch_get_main_queue(), teardown);
    }
}

void tlm_selection_activity_invalidate(void *ptr, int32_t reason) {
    if (!ptr) return;
    TlmActivityMonitor *m = (__bridge TlmActivityMonitor *)ptr;
    [m invalidateWith:(reason > 0 ? reason : 4)];
}

int32_t tlm_selection_activity_reason(void *ptr) {
    if (!ptr) return 0;
    TlmActivityMonitor *m = (__bridge TlmActivityMonitor *)ptr;
    return __c11_atomic_load(&m->_reason, __ATOMIC_SEQ_CST);
}

void tlm_selection_activity_free(void *ptr) {
    if (!ptr) return;
    tlm_selection_activity_stop_monitors(ptr);
    TlmActivityMonitor *m = (__bridge_transfer TlmActivityMonitor *)ptr;
    (void)m;
}

// --- Pasteboard & Promised Paste Receipt ---
@interface TlmPasteboardSnapshot : NSObject
@property (nonatomic, strong) NSArray<NSDictionary<NSString *, NSData *> *> *items;
@end
@implementation TlmPasteboardSnapshot
@end

@interface TlmPasteReceipt : NSObject <NSPasteboardItemDataProvider> {
@public
    _Atomic bool _wasRead;
}
@property (nonatomic, copy) NSString *text;
@end
@implementation TlmPasteReceipt
- (void)pasteboard:(NSPasteboard *)pasteboard item:(NSPasteboardItem *)item provideDataForType:(NSPasteboardType)type {
    __c11_atomic_store(&_wasRead, true, __ATOMIC_SEQ_CST);
    [item setString:self.text forType:type];
}
@end

int64_t tlm_pasteboard_change_count(void) {
    @autoreleasepool {
        return (int64_t)[[NSPasteboard generalPasteboard] changeCount];
    }
}

char *tlm_pasteboard_get_string(void) {
    @autoreleasepool {
        NSString *s = [[NSPasteboard generalPasteboard] stringForType:NSPasteboardTypeString];
        return tlm_ax_dup(s);
    }
}

void tlm_pasteboard_set_string(const char *text) {
    if (!text) return;
    @autoreleasepool {
        NSString *s = [NSString stringWithUTF8String:text];
        if (!s) return;
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        [pb clearContents];
        [pb setString:s forType:NSPasteboardTypeString];
    }
}

void *tlm_pasteboard_snapshot_create(void) {
    @autoreleasepool {
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        NSArray<NSPasteboardItem *> *pbItems = [pb pasteboardItems] ?: @[];
        NSMutableArray *stored = [NSMutableArray arrayWithCapacity:pbItems.count];
        for (NSPasteboardItem *item in pbItems) {
            NSMutableDictionary<NSString *, NSData *> *dict = [NSMutableDictionary dictionary];
            for (NSPasteboardType t in item.types) {
                NSData *d = [item dataForType:t];
                if (d) dict[t] = d;
            }
            [stored addObject:dict];
        }
        TlmPasteboardSnapshot *snap = [[TlmPasteboardSnapshot alloc] init];
        snap.items = stored;
        return (__bridge_retained void *)snap;
    }
}

void tlm_pasteboard_snapshot_restore(void *snap_ptr, int64_t expected_change_count) {
    if (!snap_ptr) return;
    @autoreleasepool {
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        if ((int64_t)[pb changeCount] != expected_change_count) return;
        TlmPasteboardSnapshot *snap = (__bridge TlmPasteboardSnapshot *)snap_ptr;
        [pb clearContents];
        NSMutableArray<NSPasteboardItem *> *items = [NSMutableArray arrayWithCapacity:snap.items.count];
        for (NSDictionary<NSString *, NSData *> *types in snap.items) {
            NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
            for (NSString *t in types) {
                [item setData:types[t] forType:t];
            }
            [items addObject:item];
        }
        if (items.count > 0) {
            [pb writeObjects:items];
        }
    }
}

void tlm_pasteboard_snapshot_free(void *snap_ptr) {
    if (!snap_ptr) return;
    TlmPasteboardSnapshot *snap = (__bridge_transfer TlmPasteboardSnapshot *)snap_ptr;
    (void)snap;
}

void tlm_post_cmd_key(uint16_t key_code, int32_t pid) {
    CGEventSourceRef source = CGEventSourceCreate(kCGEventSourceStateCombinedSessionState);
    CGEventRef down = CGEventCreateKeyboardEvent(source, (CGKeyCode)key_code, true);
    CGEventRef up = CGEventCreateKeyboardEvent(source, (CGKeyCode)key_code, false);
    if (down) {
        CGEventSetFlags(down, kCGEventFlagMaskCommand);
        CGEventSetIntegerValueField(down, kCGEventSourceUserData, TLM_EVENT_MARKER);
        CGEventPostToPid((pid_t)pid, down);
        CFRelease(down);
    }
    if (up) {
        CGEventSetFlags(up, kCGEventFlagMaskCommand);
        CGEventSetIntegerValueField(up, kCGEventSourceUserData, TLM_EVENT_MARKER);
        CGEventPostToPid((pid_t)pid, up);
        CFRelease(up);
    }
    if (source) CFRelease(source);
}

void *tlm_promised_paste_start(const char *text, int32_t pid, uint16_t key_code, int64_t expected_change_count, int64_t *out_new_change_count) {
    if (!text) return NULL;
    @autoreleasepool {
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        if ((int64_t)[pb changeCount] != expected_change_count) {
            return NULL;
        }
        NSString *nsText = [NSString stringWithUTF8String:text];
        if (!nsText) return NULL;
        TlmPasteReceipt *receipt = [[TlmPasteReceipt alloc] init];
        receipt.text = nsText;
        __c11_atomic_store(&receipt->_wasRead, false, __ATOMIC_SEQ_CST);

        NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
        [item setDataProvider:receipt forTypes:@[NSPasteboardTypeString]];
        [item setData:[NSData data] forType:@"org.nspasteboard.TransientType"];
        [pb clearContents];
        [pb writeObjects:@[item]];
        int64_t mark = (int64_t)[pb changeCount];
        if (out_new_change_count) *out_new_change_count = mark;

        tlm_post_cmd_key(key_code, pid);
        return (__bridge_retained void *)receipt;
    }
}

bool tlm_promised_paste_was_read(void *receipt_ptr) {
    if (!receipt_ptr) return false;
    TlmPasteReceipt *receipt = (__bridge TlmPasteReceipt *)receipt_ptr;
    return __c11_atomic_load(&receipt->_wasRead, __ATOMIC_SEQ_CST);
}

void tlm_promised_paste_free(void *receipt_ptr) {
    if (!receipt_ptr) return;
    TlmPasteReceipt *receipt = (__bridge_transfer TlmPasteReceipt *)receipt_ptr;
    (void)receipt;
}
