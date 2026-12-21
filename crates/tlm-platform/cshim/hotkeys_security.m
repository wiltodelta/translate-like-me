#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#import <Foundation/Foundation.h>
#import <Security/Security.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/ucred.h>
#include <unistd.h>

#ifndef LOCAL_PEERCRED
#define LOCAL_PEERCRED 0x001
#endif
#ifndef LOCAL_PEERTOKEN
#define LOCAL_PEERTOKEN 0x006
#endif

// --- Carbon Global Hotkeys ---
typedef void (*TlmHotKeyCallbackFn)(uintptr_t ctx, uint32_t hotkey_id, bool is_release);

static uintptr_t g_hotkey_ctx = 0;
static TlmHotKeyCallbackFn g_hotkey_cb = NULL;
static EventHandlerRef g_hotkey_handler = NULL;

static OSStatus tlm_carbon_hotkey_handler(EventHandlerCallRef nextHandler, EventRef event, void *userData) {
    (void)nextHandler;
    (void)userData;
    EventHotKeyID hkID = {0, 0};
    if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL, sizeof(hkID), NULL, &hkID) != noErr
        || hkID.signature != 0x544C4D45) {
        return eventNotHandledErr;
    }
    UInt32 kind = GetEventKind(event);
    if (g_hotkey_cb) {
        g_hotkey_cb(g_hotkey_ctx, hkID.id, kind == kEventHotKeyReleased);
    }
    return noErr;
}

void tlm_hotkey_set_callback(uintptr_t ctx, TlmHotKeyCallbackFn cb) {
    g_hotkey_ctx = ctx;
    g_hotkey_cb = cb;
    if (!g_hotkey_handler && cb) {
        EventTypeSpec specs[2] = {
            {kEventClassKeyboard, kEventHotKeyPressed},
            {kEventClassKeyboard, kEventHotKeyReleased},
        };
        InstallEventHandler(GetApplicationEventTarget(), tlm_carbon_hotkey_handler, 2, specs, NULL, &g_hotkey_handler);
    }
}

void *tlm_hotkey_register(uint32_t id, uint32_t key_code, uint32_t modifiers, int32_t *out_status) {
    EventHotKeyID hkID = {0x544C4D45, id}; // 'TLME'
    EventHotKeyRef ref = NULL;
    OSStatus st = RegisterEventHotKey(key_code, modifiers, hkID, GetApplicationEventTarget(), 0, &ref);
    if (out_status) *out_status = (int32_t)st;
    return (st == noErr) ? (void *)ref : NULL;
}

void tlm_hotkey_unregister(void *ref) {
    if (ref) {
        UnregisterEventHotKey((EventHotKeyRef)ref);
    }
}

// --- NSEvent Option-Hold Monitor ---
typedef void (*TlmOptionEventFn)(
    uintptr_t ctx,
    uint32_t event_type,
    uint16_t key_code,
    uint64_t modifier_flags,
    uint64_t momentum_phase
);
typedef void (*TlmReleaseCtxFn)(uintptr_t ctx);

@interface TlmOptionMonitorState : NSObject {
@public
    _Atomic bool stopped;
    uintptr_t ctx;
    TlmReleaseCtxFn releaseCtx;
}
@property (nonatomic, strong) id globalMonitor;
@property (nonatomic, strong) id localMonitor;
@end
@implementation TlmOptionMonitorState
- (void)releaseContextIfNeeded {
    if (self->releaseCtx && self->ctx) {
        TlmReleaseCtxFn rel = self->releaseCtx;
        uintptr_t c = self->ctx;
        self->releaseCtx = NULL;
        self->ctx = 0;
        rel(c);
    }
}
- (void)dealloc {
    [self releaseContextIfNeeded];
}
@end

uint64_t tlm_current_modifier_flags(void) {
    return (uint64_t)[NSEvent modifierFlags];
}

void *tlm_option_monitor_start(
    uintptr_t ctx,
    TlmOptionEventFn cb,
    TlmReleaseCtxFn release_ctx,
    bool *out_has_global,
    int32_t *out_count
) {
    TlmOptionMonitorState *st = [[TlmOptionMonitorState alloc] init];
    atomic_init(&st->stopped, false);
    st->ctx = ctx;
    st->releaseCtx = release_ctx;

    __block bool hasGlobal = false;
    __block int32_t count = 0;
    void (^setup)(void) = ^{
        if (atomic_load(&st->stopped)) {
            return;
        }
        NSEventMask mask = NSEventMaskFlagsChanged | NSEventMaskKeyDown | NSEventMaskKeyUp |
                           NSEventMaskScrollWheel | NSEventMaskLeftMouseDown | NSEventMaskRightMouseDown |
                           NSEventMaskOtherMouseDown | NSEventMaskLeftMouseUp | NSEventMaskRightMouseUp |
                           NSEventMaskOtherMouseUp | NSEventMaskLeftMouseDragged | NSEventMaskRightMouseDragged |
                           NSEventMaskOtherMouseDragged;
        void (^observe)(NSEvent *) = ^(NSEvent *ev) {
            if (atomic_load(&st->stopped)) {
                return;
            }
            uint32_t type = (uint32_t)ev.type;
            uint16_t code = (ev.type == NSEventTypeFlagsChanged) ? ev.keyCode : 0;
            uint64_t flags = (uint64_t)ev.modifierFlags;
            uint64_t mom = (ev.type == NSEventTypeScrollWheel) ? (uint64_t)ev.momentumPhase : 0;
            if (cb) cb(ctx, type, code, flags, mom);
        };
        st.globalMonitor = [NSEvent addGlobalMonitorForEventsMatchingMask:mask handler:observe];
        if (st.globalMonitor) { hasGlobal = true; count++; }
        st.localMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:^NSEvent *(NSEvent *ev) {
            observe(ev);
            return ev;
        }];
        if (st.localMonitor) { count++; }
    };
    if ([NSThread isMainThread]) {
        setup();
    } else if (NSApp && [NSApp isRunning]) {
        dispatch_async(dispatch_get_main_queue(), setup);
    }
    if (out_has_global) *out_has_global = hasGlobal;
    if (out_count) *out_count = count;
    return (__bridge_retained void *)st;
}

void tlm_option_monitor_stop(void *ptr) {
    if (!ptr) return;
    TlmOptionMonitorState *st = (__bridge_transfer TlmOptionMonitorState *)ptr;
    atomic_store(&st->stopped, true);
    void (^teardown)(void) = ^{
        if (st.globalMonitor) { [NSEvent removeMonitor:st.globalMonitor]; st.globalMonitor = nil; }
        if (st.localMonitor) { [NSEvent removeMonitor:st.localMonitor]; st.localMonitor = nil; }
        [st releaseContextIfNeeded];
    };
    if ([NSThread isMainThread] || !(NSApp && [NSApp isRunning])) {
        teardown();
    } else {
        dispatch_async(dispatch_get_main_queue(), teardown);
    }
}

// --- Bridge Peer Security (LOCAL_PEERCRED + LOCAL_PEERTOKEN + SecCode) ---
bool tlm_verify_socket_peer(
    int32_t fd,
    bool same_user_only,
    const char *team_id,
    const char *allowed_dev_ids_json,
    bool is_server_verifying_client
) {
    struct xucred cred;
    memset(&cred, 0, sizeof(cred));
    socklen_t credLen = sizeof(cred);
    if (getsockopt(fd, SOL_LOCAL, LOCAL_PEERCRED, &cred, &credLen) != 0 || credLen != sizeof(cred)) {
        return false;
    }
    if (cred.cr_uid != getuid()) {
        return false;
    }
    if (same_user_only) {
        return true;
    }
    if (!team_id) return false;

    audit_token_t token;
    memset(&token, 0, sizeof(token));
    socklen_t tokenLen = sizeof(token);
    if (getsockopt(fd, SOL_LOCAL, LOCAL_PEERTOKEN, &token, &tokenLen) != 0 || tokenLen != sizeof(token)) {
        return false;
    }

    @autoreleasepool {
        NSData *auditData = [NSData dataWithBytes:&token length:sizeof(token)];
        NSDictionary *attrs = @{(__bridge id)kSecGuestAttributeAudit: auditData};
        SecCodeRef guest = NULL;
        OSStatus status = SecCodeCopyGuestWithAttributes(NULL, (__bridge CFDictionaryRef)attrs, kSecCSDefaultFlags, &guest);
        if (status != errSecSuccess || !guest) {
            if (!is_server_verifying_client) {
                return true;
            }
            return false;
        }

        NSString *team = [NSString stringWithUTF8String:team_id];
        NSString *spec = [NSString stringWithFormat:@"anchor apple generic and certificate leaf[subject.OU] = \"%@\"", team];
        SecRequirementRef req = NULL;
        bool matched = false;
        if (SecRequirementCreateWithString((__bridge CFStringRef)spec, kSecCSDefaultFlags, &req) == errSecSuccess && req) {
            if (SecCodeCheckValidity(guest, kSecCSDefaultFlags, req) == errSecSuccess) {
                matched = true;
            }
            CFRelease(req);
        }

        if (!matched && allowed_dev_ids_json && strlen(allowed_dev_ids_json) > 0) {
            NSData *raw = [NSData dataWithBytes:allowed_dev_ids_json length:strlen(allowed_dev_ids_json)];
            NSArray *allowed = [NSJSONSerialization JSONObjectWithData:raw options:0 error:nil];
            if ([allowed isKindOfClass:[NSArray class]] && allowed.count > 0) {
                SecStaticCodeRef staticCode = NULL;
                if (SecCodeCopyStaticCode(guest, kSecCSDefaultFlags, &staticCode) == errSecSuccess && staticCode) {
                    CFDictionaryRef infoRef = NULL;
                    if (SecCodeCopySigningInformation(staticCode, kSecCSDefaultFlags, &infoRef) == errSecSuccess && infoRef) {
                        NSDictionary *info = CFBridgingRelease(infoRef);
                        NSString *ident = info[(__bridge NSString *)kSecCodeInfoIdentifier];
                        if (ident && [allowed containsObject:ident]) {
                            matched = true;
                        }
                    }
                    CFRelease(staticCode);
                }
            }
        }
        CFRelease(guest);
        return matched;
    }
}

// --- NSWorkspace Bridge App Launch Observer ---
typedef void (*TlmBridgeLaunchFn)(uintptr_t ctx);

@interface TlmBridgeLaunchObserver : NSObject {
@public
    _Atomic bool stopped;
    uintptr_t ctx;
    TlmReleaseCtxFn releaseCtx;
}
@property (nonatomic, strong) id token;
@end

@implementation TlmBridgeLaunchObserver
- (void)dealloc {
    if (self->releaseCtx && self->ctx) {
        self->releaseCtx(self->ctx);
    }
}
@end

void *tlm_bridge_launch_observer_start(
    uintptr_t ctx,
    TlmBridgeLaunchFn cb,
    TlmReleaseCtxFn release_ctx
) {
    @autoreleasepool {
        TlmBridgeLaunchObserver *holder = [[TlmBridgeLaunchObserver alloc] init];
        atomic_init(&holder->stopped, false);
        holder->ctx = ctx;
        holder->releaseCtx = release_ctx;
        NSNotificationCenter *nc = [[NSWorkspace sharedWorkspace] notificationCenter];
        __weak TlmBridgeLaunchObserver *weakHolder = holder;
        id obs = [nc addObserverForName:NSWorkspaceDidLaunchApplicationNotification
                                 object:nil
                                  queue:nil
                             usingBlock:^(NSNotification *note) {
            TlmBridgeLaunchObserver *strongHolder = weakHolder;
            if (!strongHolder || atomic_load(&strongHolder->stopped)) {
                return;
            }
            NSRunningApplication *app = note.userInfo[NSWorkspaceApplicationKey];
            NSString *bid = [app bundleIdentifier];
            if ([bid isEqualToString:@"com.wiltodelta.translatelikeme.bridge"] ||
                [bid isEqualToString:@"com.wiltodelta.translatelikeme.bridge.dev"]) {
                if (cb) cb(strongHolder->ctx);
            }
        }];
        holder.token = obs;
        return (__bridge_retained void *)holder;
    }
}

void tlm_bridge_launch_observer_stop(void *ptr) {
    if (!ptr) return;
    @autoreleasepool {
        TlmBridgeLaunchObserver *holder = (__bridge_transfer TlmBridgeLaunchObserver *)ptr;
        atomic_store(&holder->stopped, true);
        if (holder.token) {
            [[[NSWorkspace sharedWorkspace] notificationCenter] removeObserver:holder.token];
            holder.token = nil;
        }
    }
}
