#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#import <CoreFoundation/CoreFoundation.h>
#import <Foundation/Foundation.h>
#import <NaturalLanguage/NaturalLanguage.h>
#import <Network/Network.h>
#import <Security/Security.h>
#import <ServiceManagement/ServiceManagement.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unicode/uchar.h>

static char *tlm_dup_nsstring(NSString *str) {
    if (!str) {
        return NULL;
    }
    const char *utf8 = [str UTF8String];
    return utf8 ? strdup(utf8) : NULL;
}

static char *tlm_json_encode(id obj) {
    if (!obj || ![NSJSONSerialization isValidJSONObject:obj]) {
        return NULL;
    }
    NSData *data = [NSJSONSerialization dataWithJSONObject:obj options:0 error:nil];
    if (!data) {
        return NULL;
    }
    NSString *str = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    return tlm_dup_nsstring(str);
}

void tlm_open_url(const char *url_str) {
    if (!url_str) return;
    @autoreleasepool {
        NSString *raw = [NSString stringWithUTF8String:url_str];
        NSURL *url = raw ? [NSURL URLWithString:raw] : nil;
        if (url) {
            [[NSWorkspace sharedWorkspace] openURL:url];
        }
    }
}

bool tlm_open_app_bundle_id(const char *bundle_id) {
    if (!bundle_id) return false;
    @autoreleasepool {
        NSString *bid = [NSString stringWithUTF8String:bundle_id];
        if (!bid) return false;
        NSURL *url = [[NSWorkspace sharedWorkspace] URLForApplicationWithBundleIdentifier:bid];
        if (!url) return false;
        NSWorkspaceOpenConfiguration *cfg = [NSWorkspaceOpenConfiguration configuration];
        [[NSWorkspace sharedWorkspace] openApplicationAtURL:url configuration:cfg completionHandler:nil];
        return true;
    }
}

int32_t tlm_launch_at_login_status(void) {
    @autoreleasepool {
        return (int32_t)[[SMAppService mainAppService] status];
    }
}

char *tlm_set_launch_at_login(bool enabled, bool *out_requires_approval) {
    @autoreleasepool {
        SMAppService *svc = [SMAppService mainAppService];
        NSError *err = nil;
        BOOL ok = enabled ? [svc registerAndReturnError:&err] : [svc unregisterAndReturnError:&err];
        if (!ok && err) {
            if (out_requires_approval) *out_requires_approval = false;
            return tlm_dup_nsstring([err localizedDescription]);
        }
        if (out_requires_approval) {
            *out_requires_approval = enabled && ([svc status] == SMAppServiceStatusRequiresApproval);
        }
        return NULL;
    }
}

uint64_t tlm_physical_memory(void) {
    return [[NSProcessInfo processInfo] physicalMemory];
}

int64_t tlm_available_storage_important(const char *path) {
    if (!path) return -1;
    @autoreleasepool {
        NSString *nsPath = [NSString stringWithUTF8String:path];
        if (!nsPath) return -1;
        NSURL *url = [NSURL fileURLWithPath:nsPath];
        NSNumber *bytes = nil;
        if ([url getResourceValue:&bytes forKey:NSURLVolumeAvailableCapacityForImportantUsageKey error:nil] && bytes) {
            return [bytes longLongValue];
        }
        return -1;
    }
}

int64_t tlm_system_free_size(const char *path) {
    if (!path) return -1;
    @autoreleasepool {
        NSString *nsPath = [NSString stringWithUTF8String:path];
        if (!nsPath) return -1;
        NSDictionary *attrs = [[NSFileManager defaultManager] attributesOfFileSystemForPath:nsPath error:nil];
        NSNumber *bytes = attrs[NSFileSystemFreeSize];
        return bytes ? [bytes longLongValue] : -1;
    }
}

char *tlm_group_container_path(const char *group_id) {
    if (!group_id) return NULL;
    @autoreleasepool {
        NSString *gid = [NSString stringWithUTF8String:group_id];
        if (!gid) return NULL;
        NSURL *url = [[NSFileManager defaultManager] containerURLForSecurityApplicationGroupIdentifier:gid];
        return url ? tlm_dup_nsstring([url path]) : NULL;
    }
}

char *tlm_home_directory(void) {
    @autoreleasepool {
        return tlm_dup_nsstring(NSHomeDirectory());
    }
}

char *tlm_application_support_directory(void) {
    @autoreleasepool {
        NSURL *url = [[[NSFileManager defaultManager] URLsForDirectory:NSApplicationSupportDirectory
                                                             inDomains:NSUserDomainMask] firstObject];
        return url ? tlm_dup_nsstring([url path]) : NULL;
    }
}

void tlm_remove_legacy_keychain_keys(const char *service) {
    if (!service) return;
    @autoreleasepool {
        NSString *svc = [NSString stringWithUTF8String:service];
        if (!svc) return;
        NSArray<NSString *> *accounts = @[@"anthropicKey", @"openaiKey"];
        for (NSString *account in accounts) {
            NSDictionary *query = @{
                (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
                (__bridge id)kSecAttrService: svc,
                (__bridge id)kSecAttrAccount: account,
            };
            SecItemDelete((__bridge CFDictionaryRef)query);
        }
    }
}

char *tlm_argument_domain_keys_json(const void *defs_or_null) {
    @autoreleasepool {
        NSUserDefaults *defs = defs_or_null
            ? (__bridge NSUserDefaults *)defs_or_null
            : [NSUserDefaults standardUserDefaults];
        NSDictionary *dom = [defs volatileDomainForName:NSArgumentDomain];
        return tlm_json_encode([dom allKeys] ?: @[]);
    }
}

char *tlm_argument_domain_string(const void *defs_or_null, const char *key) {
    if (!key) return NULL;
    @autoreleasepool {
        NSString *nsKey = [NSString stringWithUTF8String:key];
        NSUserDefaults *defs = defs_or_null
            ? (__bridge NSUserDefaults *)defs_or_null
            : [NSUserDefaults standardUserDefaults];
        NSDictionary *dom = [defs volatileDomainForName:NSArgumentDomain];
        id val = dom[nsKey];
        if ([val isKindOfClass:[NSString class]]) {
            return tlm_dup_nsstring((NSString *)val);
        }
        return NULL;
    }
}

char *tlm_interface_locale_identifier(void) {
    @autoreleasepool {
        NSString *first = [[[NSBundle mainBundle] preferredLocalizations] firstObject] ?: @"en";
        return tlm_dup_nsstring(first);
    }
}

@interface TlmLocaleScriptCatalog : NSObject
@property (nonatomic, copy) NSArray<NSString *> *listedCodes;
@property (nonatomic, copy) NSDictionary<NSString *, NSArray<NSString *> *> *multiScriptCandidatesByLang;
@property (nonatomic, copy) NSDictionary<NSString *, NSString *> *uniqueRegionScripts;
@end

@implementation TlmLocaleScriptCatalog
@end

static void tlm_add_to_set_map(
    NSMutableDictionary<NSString *, NSMutableSet<NSString *> *> *map,
    NSString *key,
    NSString *value
) {
    NSMutableSet<NSString *> *set = map[key];
    if (!set) {
        set = [NSMutableSet set];
        map[key] = set;
    }
    if (value) {
        [set addObject:value];
    }
}

static TlmLocaleScriptCatalog *tlm_locale_script_catalog(void) {
    static TlmLocaleScriptCatalog *catalog = nil;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        NSMutableDictionary<NSString *, NSMutableSet<NSString *> *> *scriptsByLang = [NSMutableDictionary dictionary];
        NSMutableDictionary<NSString *, NSMutableSet<NSString *> *> *scriptsByLangRegion = [NSMutableDictionary dictionary];
        for (NSString *ident in [NSLocale availableLocaleIdentifiers]) {
            NSDictionary<NSString *, NSString *> *comps = [NSLocale componentsFromLocaleIdentifier:ident];
            NSString *lang = comps[NSLocaleLanguageCode];
            if (!lang || lang.length == 0) continue;
            NSString *script = comps[NSLocaleScriptCode];
            NSString *validScript = (script && script.length > 0 && ![script isEqualToString:@"Aran"]) ? script : nil;
            tlm_add_to_set_map(scriptsByLang, lang, validScript);
            NSString *region = comps[NSLocaleCountryCode];
            if (validScript && region && region.length > 0) {
                NSString *key = [NSString stringWithFormat:@"%@-%@", lang, region];
                tlm_add_to_set_map(scriptsByLangRegion, key, validScript);
            }
        }
        NSMutableArray<NSString *> *codes = [NSMutableArray array];
        NSMutableDictionary<NSString *, NSArray<NSString *> *> *multiCandidates = [NSMutableDictionary dictionary];
        for (NSString *lang in scriptsByLang) {
            NSSet<NSString *> *found = scriptsByLang[lang];
            if ([lang isEqualToString:@"pt"]) {
                [codes addObject:@"pt-BR"];
                [codes addObject:@"pt-PT"];
            } else if (found.count > 1) {
                NSMutableArray<NSString *> *tags = [NSMutableArray arrayWithCapacity:found.count];
                for (NSString *sc in [[found allObjects] sortedArrayUsingSelector:@selector(compare:)]) {
                    NSString *tag = [NSString stringWithFormat:@"%@-%@", lang, sc];
                    [codes addObject:tag];
                    [tags addObject:tag];
                }
                multiCandidates[lang] = tags;
            } else {
                [codes addObject:lang];
            }
        }
        NSMutableDictionary<NSString *, NSString *> *uniqueRegions = [NSMutableDictionary dictionary];
        for (NSString *key in scriptsByLangRegion) {
            if (scriptsByLangRegion[key].count == 1) {
                uniqueRegions[key] = [scriptsByLangRegion[key] anyObject];
            }
        }
        TlmLocaleScriptCatalog *built = [[TlmLocaleScriptCatalog alloc] init];
        built.listedCodes = codes;
        built.multiScriptCandidatesByLang = multiCandidates;
        built.uniqueRegionScripts = uniqueRegions;
        catalog = built;
    });
    return catalog;
}

char *tlm_available_languages_json(const char *interface_locale_id) {
    @autoreleasepool {
        NSArray<NSString *> *codes = tlm_locale_script_catalog().listedCodes;
        NSLocale *english = [NSLocale localeWithLocaleIdentifier:@"en"];
        NSString *uiID = interface_locale_id ? [NSString stringWithUTF8String:interface_locale_id] : @"en";
        NSLocale *uiLocale = [NSLocale localeWithLocaleIdentifier:(uiID ?: @"en")];
        NSMutableArray<NSDictionary *> *items = [NSMutableArray arrayWithCapacity:codes.count];
        for (NSString *code in codes) {
            NSString *enName = [english localizedStringForLocaleIdentifier:code] ?: code;
            NSString *rawDisp = [uiLocale localizedStringForLocaleIdentifier:code];
            NSString *disp = code;
            if (rawDisp && rawDisp.length > 0) {
                NSRange firstRange = [rawDisp rangeOfComposedCharacterSequenceAtIndex:0];
                NSString *head = [[rawDisp substringWithRange:firstRange] uppercaseStringWithLocale:uiLocale];
                disp = [head stringByAppendingString:[rawDisp substringFromIndex:NSMaxRange(firstRange)]];
            }
            [items addObject:@{
                @"code": code,
                @"name": enName,
                @"displayName": disp,
            }];
        }
        [items sortUsingComparator:^NSComparisonResult(NSDictionary *a, NSDictionary *b) {
            return [a[@"displayName"] localizedStandardCompare:b[@"displayName"]];
        }];
        return tlm_json_encode(items);
    }
}

char *tlm_localized_language_display_name(const char *code, const char *locale_id) {
    if (!code || !locale_id) return NULL;
    @autoreleasepool {
        NSString *c = [NSString stringWithUTF8String:code];
        NSString *lid = [NSString stringWithUTF8String:locale_id];
        if (!c || !lid) return NULL;
        NSLocale *loc = [NSLocale localeWithLocaleIdentifier:lid];
        NSString *raw = [loc localizedStringForLocaleIdentifier:c];
        if (!raw || raw.length == 0) return tlm_dup_nsstring(c);
        NSRange firstRange = [raw rangeOfComposedCharacterSequenceAtIndex:0];
        NSString *head = [[raw substringWithRange:firstRange] uppercaseStringWithLocale:loc];
        return tlm_dup_nsstring([head stringByAppendingString:[raw substringFromIndex:NSMaxRange(firstRange)]]);
    }
}

char *tlm_english_language_name_for_code(const char *lang_code) {
    if (!lang_code) return NULL;
    @autoreleasepool {
        NSString *c = [NSString stringWithUTF8String:lang_code];
        if (!c) return NULL;
        NSLocale *en = [NSLocale localeWithLocaleIdentifier:@"en"];
        NSString *name = [en localizedStringForLanguageCode:c];
        return tlm_dup_nsstring(name);
    }
}

// Expands likely script subtags for multi-script locales using only public
// Foundation and CoreFoundation APIs (App Store Guideline 2.5.1 forbids linking
// non-public ICU symbols such as uloc_addLikelySubtags).
static NSString *tlm_expand_maximal_tag(NSString *canonical) {
    NSDictionary *comps = [NSLocale componentsFromLocaleIdentifier:canonical];
    NSString *lang = comps[NSLocaleLanguageCode];
    NSString *script = comps[NSLocaleScriptCode];
    NSString *region = comps[NSLocaleCountryCode];
    if (!lang || lang.length == 0 || (script && script.length > 0)) {
        return canonical;
    }
    TlmLocaleScriptCatalog *catalog = tlm_locale_script_catalog();
    NSString *resolvedScript = nil;
    if (region && region.length > 0) {
        NSString *key = [NSString stringWithFormat:@"%@-%@", lang, region];
        resolvedScript = catalog.uniqueRegionScripts[key];
    }
    if (!resolvedScript) {
        NSArray<NSString *> *candidates = catalog.multiScriptCandidatesByLang[lang];
        if (candidates.count > 0) {
            NSArray<NSString *> *preferred = CFBridgingRelease(
                CFBundleCopyLocalizationsForPreferences(
                    (__bridge CFArrayRef)candidates,
                    (__bridge CFArrayRef)@[canonical]));
            NSString *best = preferred.firstObject;
            if (best) {
                NSDictionary *bestComps = [NSLocale componentsFromLocaleIdentifier:best];
                if ([bestComps[NSLocaleLanguageCode] isEqualToString:lang]) {
                    resolvedScript = bestComps[NSLocaleScriptCode];
                }
            }
        }
    }
    if (!resolvedScript || resolvedScript.length == 0) {
        return canonical;
    }
    if (region && region.length > 0) {
        return [NSString stringWithFormat:@"%@-%@-%@", lang, resolvedScript, region];
    }
    return [NSString stringWithFormat:@"%@-%@", lang, resolvedScript];
}

char *tlm_canonical_and_maximal_tag_json(const char *identifier) {
    if (!identifier) return NULL;
    @autoreleasepool {
        NSString *raw = [NSString stringWithUTF8String:identifier];
        if (!raw) return NULL;
        NSString *tag = [raw stringByReplacingOccurrencesOfString:@"_" withString:@"-"];
        NSString *canonical = [NSLocale canonicalLanguageIdentifierFromString:tag] ?: tag;
        NSString *maximal = tlm_expand_maximal_tag(canonical);
        NSLocale *loc = [NSLocale localeWithLocaleIdentifier:canonical];
        NSString *langCode = [loc languageCode] ?: @"";
        return tlm_json_encode(@{
            @"canonical": canonical,
            @"maximal": maximal,
            @"languageCode": langCode,
        });
    }
}

char *tlm_preferred_languages_json(void) {
    @autoreleasepool {
        return tlm_json_encode([NSLocale preferredLanguages] ?: @[]);
    }
}

static void tlm_run_on_main_if_app_running(dispatch_block_t block) {
    if (![NSThread isMainThread] && NSApp && [NSApp isRunning]) {
        dispatch_sync(dispatch_get_main_queue(), block);
    } else {
        block();
    }
}

char *tlm_keyboard_languages_json(void) {
    __block char *result = NULL;
    tlm_run_on_main_if_app_running(^{
        @autoreleasepool {
            NSDictionary *filter = @{(__bridge NSString *)kTISPropertyInputSourceCategory: (__bridge id)kTISCategoryKeyboardInputSource};
            CFArrayRef list = TISCreateInputSourceList((__bridge CFDictionaryRef)filter, false);
            if (!list) {
                result = tlm_json_encode(@[]);
                return;
            }
            NSArray *sources = CFBridgingRelease(list);
            NSMutableArray<NSString *> *langs = [NSMutableArray array];
            for (id src in sources) {
                TISInputSourceRef ref = (__bridge TISInputSourceRef)src;
                CFArrayRef prop = TISGetInputSourceProperty(ref, kTISPropertyInputSourceLanguages);
                if (prop && CFArrayGetCount(prop) > 0) {
                    CFStringRef first = CFArrayGetValueAtIndex(prop, 0);
                    if (first && CFGetTypeID(first) == CFStringGetTypeID()) {
                        [langs addObject:(__bridge NSString *)first];
                    }
                }
            }
            result = tlm_json_encode(langs);
        }
    });
    return result;
}

uint16_t tlm_key_code_typing(uint32_t scalar, uint16_t fallback) {
    __block uint16_t found = fallback;
    tlm_run_on_main_if_app_running(^{
        @autoreleasepool {
            TISInputSourceRef source = TISCopyCurrentASCIICapableKeyboardLayoutInputSource();
            if (!source) return;
            CFDataRef layoutData = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
            if (!layoutData) {
                CFRelease(source);
                return;
            }
            const UCKeyboardLayout *layout = (const UCKeyboardLayout *)CFDataGetBytePtr(layoutData);
            if (!layout) {
                CFRelease(source);
                return;
            }
            NSString *target = [[NSString alloc] initWithBytes:&scalar length:sizeof(uint32_t) encoding:NSUTF32LittleEndianStringEncoding];
            UInt32 commandMod = (UInt32)((cmdKey >> 8) & 0xFF);
            UInt32 kbdType = (UInt32)LMGetKbdType();
            UniChar chars[4];
            for (uint16_t code = 0; code < 128; code++) {
                UInt32 deadKeys = 0;
                UniCharCount actualLen = 0;
                OSStatus st = UCKeyTranslate(layout, code, kUCKeyActionDown, commandMod, kbdType,
                                             kUCKeyTranslateNoDeadKeysBit, &deadKeys, 4, &actualLen, chars);
                if (st == noErr && actualLen > 0) {
                    NSString *s = [NSString stringWithCharacters:chars length:actualLen];
                    if ([s isEqualToString:target]) {
                        found = code;
                        break;
                    }
                }
            }
            CFRelease(source);
        }
    });
    return found;
}

bool tlm_strings_case_insensitive_equal(const char *a, const char *b) {
    if (!a || !b) return false;
    @autoreleasepool {
        NSString *sa = [NSString stringWithUTF8String:a];
        NSString *sb = [NSString stringWithUTF8String:b];
        if (!sa || !sb) return false;
        return [sa caseInsensitiveCompare:sb] == NSOrderedSame;
    }
}

char *tlm_ascii_latin_lowercased(const char *text) {
    if (!text) return NULL;
    @autoreleasepool {
        NSString *s = [NSString stringWithUTF8String:text];
        if (!s) return NULL;
        NSString *transformed = [s stringByApplyingTransform:@"Any-Latin; Latin-ASCII; Lower" reverse:NO];
        return tlm_dup_nsstring(transformed ?: [s lowercaseString]);
    }
}

char *tlm_nl_dominant_language(const char *text, const char *hints_json) {
    if (!text) return NULL;
    @autoreleasepool {
        NSString *s = [NSString stringWithUTF8String:text];
        if (!s || s.length == 0) return NULL;
        NLLanguageRecognizer *rec = [[NLLanguageRecognizer alloc] init];
        if (hints_json) {
            NSData *data = [NSData dataWithBytes:hints_json length:strlen(hints_json)];
            NSArray *codes = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
            if ([codes isKindOfClass:[NSArray class]] && codes.count > 0) {
                NSMutableDictionary<NLLanguage, NSNumber *> *hints = [NSMutableDictionary dictionary];
                for (id item in codes) {
                    if ([item isKindOfClass:[NSString class]]) {
                        hints[(NLLanguage)item] = @(0.15);
                    }
                }
                rec.languageHints = hints;
            }
        }
        [rec processString:s];
        return tlm_dup_nsstring([rec dominantLanguage]);
    }
}

char *tlm_nl_leading_lexical_tag(const char *text, const char *lang_code) {
    if (!text || !lang_code) return NULL;
    @autoreleasepool {
        NSString *s = [NSString stringWithUTF8String:text];
        NSString *l = [NSString stringWithUTF8String:lang_code];
        if (!s || !l || s.length == 0) return NULL;
        NLTagger *tagger = [[NLTagger alloc] initWithTagSchemes:@[NLTagSchemeNameTypeOrLexicalClass]];
        tagger.string = s;
        [tagger setLanguage:l range:NSMakeRange(0, s.length)];
        NLTag tag = [tagger tagAtIndex:0 unit:NLTokenUnitWord scheme:NLTagSchemeNameTypeOrLexicalClass tokenRange:NULL];
        return tlm_dup_nsstring(tag);
    }
}

int64_t tlm_anchored_match_utf8_len(const char *text, const char *pattern, bool diacritic_insensitive, bool turkic_locale) {
    if (!text || !pattern) return -1;
    @autoreleasepool {
        NSString *s = [NSString stringWithUTF8String:text];
        NSString *p = [NSString stringWithUTF8String:pattern];
        if (!s || !p || p.length == 0) return -1;
        NSStringCompareOptions opts = NSAnchoredSearch | NSCaseInsensitiveSearch;
        if (diacritic_insensitive) opts |= NSDiacriticInsensitiveSearch;
        NSLocale *loc = turkic_locale ? [NSLocale localeWithLocaleIdentifier:@"tr"] : nil;
        NSRange found = [s rangeOfString:p options:opts range:NSMakeRange(0, s.length) locale:loc];
        if (found.location != 0 || found.length == 0) return -1;
        NSUInteger upper = NSMaxRange(found);
        if (upper < s.length) {
            NSRange seq = [s rangeOfComposedCharacterSequenceAtIndex:upper];
            if (seq.location != upper) return -1;
        }
        NSString *matched = [s substringToIndex:upper];
        return (int64_t)[matched lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
    }
}

uint32_t tlm_uchar_props(uint32_t scalar) {
    UChar32 c = (UChar32)scalar;
    uint32_t bits = 0;
    if (u_hasBinaryProperty(c, UCHAR_DASH)) bits |= (1u << 0);
    if (u_hasBinaryProperty(c, UCHAR_QUOTATION_MARK)) bits |= (1u << 1);
    if (u_hasBinaryProperty(c, UCHAR_S_TERM)) bits |= (1u << 2);
    int8_t cat = u_charType(c);
    if (cat == U_START_PUNCTUATION) bits |= (1u << 3);
    if (cat == U_END_PUNCTUATION) bits |= (1u << 4);
    if (cat == U_INITIAL_PUNCTUATION) bits |= (1u << 5);
    if (cat == U_NON_SPACING_MARK || cat == U_ENCLOSING_MARK || cat == U_COMBINING_SPACING_MARK) {
        bits |= (1u << 6);
    }
    return bits;
}

typedef void (*TlmHttpProgressFn)(uintptr_t ctx, int64_t written_total, int64_t expected_total);

@interface TlmDownloadDelegate : NSObject <NSURLSessionDataDelegate>
@property (nonatomic, assign) FILE *file;
@property (nonatomic, assign) int64_t startOffset;
@property (nonatomic, assign) int64_t receivedBytes;
@property (nonatomic, assign) int64_t expectedTotal;
@property (nonatomic, assign) NSInteger statusCode;
@property (nonatomic, copy) NSString *etag;
@property (nonatomic, copy) NSString *linkedEtag;
@property (nonatomic, assign) BOOL redirectedCrossOrigin;
@property (nonatomic, copy) NSString *commitHash;
@property (nonatomic, copy) NSError *streamError;
@property (nonatomic, assign) bool isTransientError;
@property (nonatomic, assign) const _Atomic bool *cancelFlag;
@property (nonatomic, assign) uintptr_t progressCtx;
@property (nonatomic, assign) TlmHttpProgressFn progressFn;
@property (nonatomic, strong) dispatch_semaphore_t doneSem;
@end

static BOOL tlm_same_origin(NSURL *a, NSURL *b) {
    if (!a || !b) return YES;
    NSString *sa = a.scheme ?: @"";
    NSString *sb = b.scheme ?: @"";
    NSString *ha = a.host ?: @"";
    NSString *hb = b.host ?: @"";
    if ([sa caseInsensitiveCompare:sb] != NSOrderedSame ||
        [ha caseInsensitiveCompare:hb] != NSOrderedSame) {
        return NO;
    }
    NSNumber *pa = a.port ?: ([sa caseInsensitiveCompare:@"https"] == NSOrderedSame ? @443 : @80);
    NSNumber *pb = b.port ?: ([sb caseInsensitiveCompare:@"https"] == NSOrderedSame ? @443 : @80);
    return [pa isEqualToNumber:pb];
}

@implementation TlmDownloadDelegate
- (void)captureMetadataFromResponse:(NSHTTPURLResponse *)http isRedirect:(BOOL)isRedirect {
    NSString *linked = [http valueForHTTPHeaderField:@"x-linked-etag"];
    if (linked.length > 0) self.linkedEtag = linked;
    NSString *commit = [http valueForHTTPHeaderField:@"x-repo-commit"];
    if (commit.length > 0) self.commitHash = commit;
    if (!isRedirect) {
        NSString *et = [http valueForHTTPHeaderField:@"etag"];
        if (et.length > 0) self.etag = et;
    }
}

- (void)URLSession:(NSURLSession *)session
              task:(NSURLSessionTask *)task
willPerformHTTPRedirection:(NSHTTPURLResponse *)response
        newRequest:(NSURLRequest *)request
 completionHandler:(void (^)(NSURLRequest * _Nullable))completionHandler {
    (void)session;
    [self captureMetadataFromResponse:response isRedirect:YES];
    if (!tlm_same_origin(task.originalRequest.URL, request.URL)) {
        self.redirectedCrossOrigin = YES;
    }
    NSMutableURLRequest *forwarded = [request mutableCopy];
    if (self.startOffset > 0 && ![forwarded valueForHTTPHeaderField:@"Range"]) {
        [forwarded setValue:[NSString stringWithFormat:@"bytes=%lld-", self.startOffset]
         forHTTPHeaderField:@"Range"];
    }
    completionHandler(forwarded);
}

- (void)URLSession:(NSURLSession *)session
          dataTask:(NSURLSessionDataTask *)dataTask
didReceiveResponse:(NSURLResponse *)response
 completionHandler:(void (^)(NSURLSessionResponseDisposition))completionHandler {
    (void)session;
    (void)dataTask;
    if ([response isKindOfClass:[NSHTTPURLResponse class]]) {
        NSHTTPURLResponse *http = (NSHTTPURLResponse *)response;
        self.statusCode = http.statusCode;
        [self captureMetadataFromResponse:http isRedirect:NO];
        int64_t contentLen = response.expectedContentLength;
        if (http.statusCode == 200 && self.startOffset > 0 && self.file) {
            fflush(self.file);
            fseeko(self.file, 0, SEEK_SET);
            ftruncate(fileno(self.file), 0);
            self.startOffset = 0;
            self.receivedBytes = 0;
        }
        self.expectedTotal = contentLen > 0 ? (self.startOffset + contentLen) : -1;
    }
    completionHandler(NSURLSessionResponseAllow);
}

- (void)URLSession:(NSURLSession *)session dataTask:(NSURLSessionDataTask *)dataTask didReceiveData:(NSData *)data {
    if (self.cancelFlag && __c11_atomic_load(self.cancelFlag, __ATOMIC_RELAXED)) {
        [dataTask cancel];
        return;
    }
    if (self.statusCode >= 400) {
        return;
    }
    if (self.file && data.length > 0) {
        size_t written = fwrite(data.bytes, 1, data.length, self.file);
        if (written != data.length) {
            self.streamError = [NSError errorWithDomain:NSCocoaErrorDomain code:NSFileWriteOutOfSpaceError userInfo:nil];
            [dataTask cancel];
            return;
        }
        self.receivedBytes += (int64_t)written;
        if (self.progressFn) {
            self.progressFn(self.progressCtx, self.startOffset + self.receivedBytes, self.expectedTotal);
        }
    }
}

- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task didCompleteWithError:(NSError *)error {
    if (error && !self.streamError) {
        self.streamError = error;
        if ([error.domain isEqualToString:NSURLErrorDomain]) {
            NSInteger c = error.code;
            bool nonTransient = (c == NSURLErrorCancelled || c == NSURLErrorBadURL ||
                                 c == NSURLErrorUnsupportedURL || c == NSURLErrorUserCancelledAuthentication ||
                                 c == NSURLErrorUserAuthenticationRequired || c == NSURLErrorCannotCreateFile ||
                                 c == NSURLErrorCannotWriteToFile);
            self.isTransientError = !nonTransient;
        }
    }
    dispatch_semaphore_signal(self.doneSem);
}
@end

int32_t tlm_http_download_file(
    const char *url_str,
    const char *dest_incomplete_path,
    int64_t resume_from,
    const _Atomic bool *cancel_flag,
    uintptr_t progress_ctx,
    TlmHttpProgressFn progress_fn,
    char **out_etag,
    char **out_linked_etag,
    char **out_commit,
    bool *out_cross_origin,
    bool *out_transient,
    char **out_error
) {
    if (!url_str || !dest_incomplete_path) return -1;
    @autoreleasepool {
        NSString *rawURL = [NSString stringWithUTF8String:url_str];
        NSURL *url = rawURL ? [NSURL URLWithString:rawURL] : nil;
        if (!url) {
            if (out_error) *out_error = strdup("Invalid download URL");
            return -1;
        }
        FILE *fp = fopen(dest_incomplete_path, resume_from > 0 ? "ab" : "wb");
        if (!fp) {
            if (out_error) *out_error = strdup("Cannot open partial download file");
            return -1;
        }
        NSMutableURLRequest *req = [NSMutableURLRequest requestWithURL:url];
        req.timeoutInterval = 30.0;
        if (resume_from > 0) {
            [req setValue:[NSString stringWithFormat:@"bytes=%lld-", resume_from] forHTTPHeaderField:@"Range"];
        }
        TlmDownloadDelegate *del = [[TlmDownloadDelegate alloc] init];
        del.file = fp;
        del.startOffset = resume_from;
        del.cancelFlag = cancel_flag;
        del.progressCtx = progress_ctx;
        del.progressFn = progress_fn;
        del.doneSem = dispatch_semaphore_create(0);

        NSURLSessionConfiguration *cfg = [NSURLSessionConfiguration ephemeralSessionConfiguration];
        NSURLSession *session = [NSURLSession sessionWithConfiguration:cfg delegate:del delegateQueue:nil];
        NSURLSessionDataTask *task = [session dataTaskWithRequest:req];
        [task resume];

        while (dispatch_semaphore_wait(del.doneSem, dispatch_time(DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC)) != 0) {
            if (cancel_flag && __c11_atomic_load(cancel_flag, __ATOMIC_RELAXED)) {
                [task cancel];
            }
        }
        [session finishTasksAndInvalidate];
        bool writeFailed = (fflush(fp) != 0);
        if (fclose(fp) != 0) writeFailed = true;
        if (writeFailed && !del.streamError && del.statusCode < 400 && del.statusCode != 0) {
            del.streamError = [NSError errorWithDomain:NSCocoaErrorDomain
                                                  code:NSFileWriteOutOfSpaceError
                                              userInfo:nil];
        }

        if (out_etag) *out_etag = tlm_dup_nsstring(del.etag);
        if (out_linked_etag) *out_linked_etag = tlm_dup_nsstring(del.linkedEtag);
        if (out_commit) *out_commit = tlm_dup_nsstring(del.commitHash);
        if (out_cross_origin) *out_cross_origin = del.redirectedCrossOrigin ? true : false;
        if (out_transient) *out_transient = del.isTransientError;
        if (del.streamError) {
            if (out_error) *out_error = tlm_dup_nsstring([del.streamError localizedDescription]);
            return -1;
        }
        if (del.statusCode >= 400 || del.statusCode == 0) {
            if (out_error) {
                NSString *msg = [NSString stringWithFormat:@"HTTP status %ld", (long)del.statusCode];
                *out_error = tlm_dup_nsstring(msg);
            }
            if (out_transient) *out_transient = (del.statusCode >= 500 || del.statusCode == 429 || del.statusCode == 408);
            return (int32_t)del.statusCode;
        }
        return (int32_t)del.statusCode;
    }
}

bool tlm_wait_for_network(const _Atomic bool *cancel_flag, double max_wait_secs) {
    @autoreleasepool {
        nw_path_monitor_t monitor = nw_path_monitor_create();
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        dispatch_queue_t q = dispatch_queue_create("com.wiltodelta.translatelikeme.netwait", DISPATCH_QUEUE_SERIAL);
        __block bool signaled = false;
        nw_path_monitor_set_queue(monitor, q);
        nw_path_monitor_set_update_handler(monitor, ^(nw_path_t path) {
            if (!signaled && nw_path_get_status(path) == nw_path_status_satisfied) {
                signaled = true;
                dispatch_semaphore_signal(sem);
            }
        });
        nw_path_monitor_start(monitor);
        bool bounded = max_wait_secs > 0;
        int64_t loops = bounded ? (int64_t)(max_wait_secs * 10.0) : 0;
        bool ok = false;
        for (int64_t i = 0; !bounded || i < loops; i++) {
            if (cancel_flag && __c11_atomic_load(cancel_flag, __ATOMIC_RELAXED)) {
                break;
            }
            if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 100 * NSEC_PER_MSEC)) == 0) {
                ok = true;
                break;
            }
        }
        nw_path_monitor_cancel(monitor);
        return ok;
    }
}
