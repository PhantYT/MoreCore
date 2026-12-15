/* Trusted Linux JDK only. This process neither loads plugins nor calls user classes. */
#include <dlfcn.h>
#include <inttypes.h>
#include <jni.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef jint (JNICALL *create_vm)(JavaVM **, void **, void *);
typedef jint (JNICALL *list_vms)(JavaVM **, jsize, jsize *);

#ifdef MC_JNI_CALLBACK_FIXTURE
#include <pthread.h>

#include "fixed_jni_fixture_bytes.h"

/* The fixture is single-threaded and may bind only this fixed callback. */
static jint host_phase;
static unsigned host_attempts;

static jint JNICALL host_step(JNIEnv *env, jclass clazz, jint code) {
    (void)env;
    (void)clazz;
    ++host_attempts;
    if (code < 1 || code > 2 || code != host_phase + 1) {
        return -64;
    }
    host_phase = code;
    return code * 11;
}

static int take_expected_exception(JNIEnv *env, jclass expected) {
    jthrowable thrown = (*env)->ExceptionOccurred(env);
    if (thrown == NULL) {
        return 0;
    }
    (*env)->ExceptionClear(env);
    int matched = (*env)->IsInstanceOf(env, thrown, expected);
    (*env)->DeleteLocalRef(env, thrown);
    return matched;
}

static int fixed_upcall(JNIEnv *env, jclass fixture) {
    jmethodID exercise = (*env)->GetStaticMethodID(env, fixture, "exercise", "(I)I");
    if (exercise == NULL) {
        return 0;
    }
    jclass unlinked = (*env)->FindClass(env, "java/lang/UnsatisfiedLinkError");
    if (unlinked == NULL) {
        return 0;
    }
    jclass missing = (*env)->FindClass(env, "java/lang/NoSuchMethodError");
    int bound = 0;
    int ok = 0;
    if (missing == NULL) {
        goto cleanup;
    }
    jvalue arg[] = {{.i = 1}};
    (void)(*env)->CallStaticIntMethodA(env, fixture, exercise, arg);
    if (!take_expected_exception(env, unlinked) || host_attempts != 0 || host_phase != 0) {
        goto cleanup;
    }

    char method_name[] = "hostStep";
    char wrong_signature[] = "(J)I";
    char signature[] = "(I)I";
    JNINativeMethod binding = {.name = method_name, .signature = wrong_signature};
    jint (JNICALL *callback)(JNIEnv *, jclass, jint) = host_step;
    /* RegisterNatives uses an opaque pointer for a native function on this Linux ABI. */
    _Static_assert(sizeof callback == sizeof binding.fnPtr, "unexpected JNI callback layout");
    memcpy(&binding.fnPtr, &callback, sizeof callback);
    jint wrong = (*env)->RegisterNatives(env, fixture, &binding, 1);
    bound = wrong == JNI_OK;
    if (wrong != JNI_ERR || !take_expected_exception(env, missing) ||
        host_attempts != 0 || host_phase != 0) {
        goto cleanup;
    }

    binding.signature = signature;
    if ((*env)->RegisterNatives(env, fixture, &binding, 1) != JNI_OK) {
        goto cleanup;
    }
    bound = 1;
    const jint codes[] = {2, 1, 2, 2};
    const jint results[] = {0, 75, 86, 0};
    const jint phases[] = {0, 1, 2, 2};
    for (size_t i = 0; i < sizeof codes / sizeof codes[0]; ++i) {
        arg[0].i = codes[i];
        jint value = (*env)->CallStaticIntMethodA(env, fixture, exercise, arg);
        if ((*env)->ExceptionCheck(env) || value != results[i] ||
            host_phase != phases[i] || host_attempts != i + 1) {
            goto cleanup;
        }
    }
    if ((*env)->UnregisterNatives(env, fixture) != JNI_OK) {
        goto cleanup;
    }
    bound = 0;
    arg[0].i = 1;
    (void)(*env)->CallStaticIntMethodA(env, fixture, exercise, arg);
    ok = take_expected_exception(env, unlinked) && host_phase == 2 && host_attempts == 4;

cleanup:
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionClear(env);
        ok = 0;
    }
    if (bound) {
        (void)(*env)->UnregisterNatives(env, fixture);
    }
    if (missing != NULL) {
        (*env)->DeleteLocalRef(env, missing);
    }
    (*env)->DeleteLocalRef(env, unlinked);
    return ok;
}

typedef struct {
    JavaVM *vm;
    jclass global_fixture;
    jmethodID advance;
    int passed;
} thread_fixture;

static void *run_attached_fixture(void *input) {
    thread_fixture *fixture = input;
    JavaVM *vm = fixture->vm;
    void *unattached = NULL;
    if ((*vm)->GetEnv(vm, &unattached, JNI_VERSION_24) != JNI_EDETACHED) {
        return NULL;
    }
    void *raw = NULL;
    if ((*vm)->AttachCurrentThread(vm, &raw, NULL) != JNI_OK) {
        return NULL;
    }
    JNIEnv *env = raw;
    void *current = NULL;
    int passed = env != NULL &&
        (*vm)->GetEnv(vm, &current, JNI_VERSION_24) == JNI_OK && current == raw;
    if (passed) {
        jclass expected = (*env)->FindClass(env, "java/lang/IllegalStateException");
        if (expected == NULL) {
            passed = 0;
        } else {
            // Recover on the same attached thread before making another call.
            jvalue invalid[] = {{.i = 8}, {.i = 8}};
            (void)(*env)->CallStaticIntMethodA(env, fixture->global_fixture, fixture->advance, invalid);
            passed = take_expected_exception(env, expected);
            (*env)->DeleteLocalRef(env, expected);
        }
    }
    if (passed) {
        jvalue args[] = {{.i = 8}, {.i = 13}};
        jint result = (*env)->CallStaticIntMethodA(env, fixture->global_fixture, fixture->advance, args);
        passed = result == 13 && !(*env)->ExceptionCheck(env);
    }
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionClear(env);
        passed = 0;
    }
    if ((*vm)->DetachCurrentThread(vm) != JNI_OK) {
        return NULL;
    }
    current = NULL;
    fixture->passed = passed && (*vm)->GetEnv(vm, &current, JNI_VERSION_24) == JNI_EDETACHED;
    return NULL;
}

static int fixed_thread(JavaVM *vm, JNIEnv *env, jclass fixture, jmethodID advance) {
    jclass shared = (*env)->NewGlobalRef(env, fixture);
    if (shared == NULL) {
        return 0;
    }
    thread_fixture data = {.vm = vm, .global_fixture = shared, .advance = advance, .passed = 0};
    pthread_t thread;
    if (pthread_create(&thread, NULL, run_attached_fixture, &data) != 0) {
        (*env)->DeleteGlobalRef(env, shared);
        return 0;
    }
    // A created joinable thread must join here. If the OS cannot join it,
    // the isolated probe cannot safely return while it holds this stack state.
    if (pthread_join(thread, NULL) != 0) {
        fputs("Could not join the owned JNI fixture thread.\n", stderr);
        _Exit(1);
    }
    (*env)->DeleteGlobalRef(env, shared);
    if (!data.passed) {
        return 0;
    }
    // The main thread sees the worker's published Java phase after it has detached.
    jvalue args[] = {{.i = 13}, {.i = 21}};
    jint result = (*env)->CallStaticIntMethodA(env, fixture, advance, args);
    return result == 21 && !(*env)->ExceptionCheck(env);
}

#ifdef MC_JNI_RUST_DECISION_FIXTURE
/* Linked only into the Rust-driven offline fixture. No production bridge ABI. */
extern int32_t morecore_fixture_classify_decision(int32_t status, int32_t value);
extern int32_t morecore_fixture_placement_scope(int32_t x, int32_t y, int32_t z,
                                                 int32_t dimension, int32_t chunk_x, int32_t chunk_z);
#include "fixed_jni_placement_bytes.h"
#include "fixed_jni_archive_loader_bytes.h"
#include "fixed_jni_archive_bytes.h"
#include "fixed_jni_dependency_host_bytes.h"
#include "fixed_jni_dependency_provider_bytes.h"
#include "fixed_jni_dependency_consumer_bytes.h"
#include "fixed_jni_dependency_empty_bytes.h"

static int fixed_owned_dependency(JNIEnv *env) {
    jclass fixture = (*env)->DefineClass(env, "OwnedDependencyLifecycle", NULL, owned_dependency_host,
                                         (jsize)sizeof owned_dependency_host);
    if (fixture == NULL) return 0;
    jmethodID run = (*env)->GetStaticMethodID(env, fixture, "runEmbedded", "([B[B[B)I");
    const jbyte *inputs[] = {owned_dependency_provider, owned_dependency_consumer, owned_dependency_empty};
    const jsize lengths[] = {sizeof owned_dependency_provider, sizeof owned_dependency_consumer,
                             sizeof owned_dependency_empty};
    jvalue args[3] = {0};
    int valid = run != NULL;
    for (size_t i = 0; valid && i < 3; ++i) {
        jbyteArray bytes = (*env)->NewByteArray(env, lengths[i]);
        args[i].l = bytes;
        if (bytes == NULL) {
            valid = 0;
            break;
        }
        (*env)->SetByteArrayRegion(env, bytes, 0, lengths[i], inputs[i]);
        valid = !(*env)->ExceptionCheck(env);
    }
    if (valid) {
        jint cycles = (*env)->CallStaticIntMethodA(env, fixture, run, args);
        valid = !(*env)->ExceptionCheck(env) && cycles == 7;
    }
    for (size_t i = 0; i < 3; ++i) {
        if (args[i].l != NULL) (*env)->DeleteLocalRef(env, args[i].l);
    }
    (*env)->DeleteLocalRef(env, fixture);
    return valid;
}

#include "fixed_jni_foreign_bytes.h"
extern int64_t morecore_fixture_foreign_begin(int32_t owner);
extern int32_t morecore_fixture_foreign_operation(int32_t owner, int64_t token, int32_t value);
extern int32_t morecore_fixture_foreign_end(int32_t owner, int64_t token);

static int fixed_foreign_call(JNIEnv *env) {
    jclass fixture = (*env)->DefineClass(env, "morecore/bridgefixture/FixedForeignCall",
                                         NULL, owned_foreign, (jsize)sizeof owned_foreign);
    if (fixture == NULL) return 0;
    jmethodID test = (*env)->GetStaticMethodID(env, fixture, "test", "(JJJ)Z");
    if (test == NULL) {
        (*env)->DeleteLocalRef(env, fixture);
        return 0;
    }
    // Same process, exact Rust symbol; no address from argv or any external input.
    int64_t (*begin)(int32_t) = morecore_fixture_foreign_begin;
    int32_t (*operation)(int32_t, int64_t, int32_t) = morecore_fixture_foreign_operation;
    int32_t (*end)(int32_t, int64_t) = morecore_fixture_foreign_end;
    jlong entry[3];
    _Static_assert(sizeof *entry == sizeof begin && sizeof *entry == sizeof operation &&
                   sizeof *entry == sizeof end, "fixture needs 64-bit function pointers");
    memcpy(&entry[0], &begin, sizeof begin);
    memcpy(&entry[1], &operation, sizeof operation);
    memcpy(&entry[2], &end, sizeof end);
    jvalue arg[] = {{.j = entry[0]}, {.j = entry[1]}, {.j = entry[2]}};
    jboolean result = (*env)->CallStaticBooleanMethodA(env, fixture, test, arg);
    (*env)->DeleteLocalRef(env, fixture);
    return !(*env)->ExceptionCheck(env) && result == JNI_TRUE;
}


static int fixed_owned_archive(JNIEnv *env) {
    jclass loader = (*env)->DefineClass(env, "J0OwnedArchiveLifecycle", NULL, owned_archive_loader,
                                        (jsize)sizeof owned_archive_loader);
    if (loader == NULL) return 0;
    jmethodID run = (*env)->GetStaticMethodID(env, loader, "runEmbedded", "([B)I");
    if (run == NULL) {
        (*env)->DeleteLocalRef(env, loader);
        return 0;
    }
    jbyteArray bytes = (*env)->NewByteArray(env, (jsize)sizeof owned_archive);
    if (bytes == NULL) {
        (*env)->DeleteLocalRef(env, loader);
        return 0;
    }
    (*env)->SetByteArrayRegion(env, bytes, 0, (jsize)sizeof owned_archive, owned_archive);
    int valid = !(*env)->ExceptionCheck(env);
    jvalue input[] = {{.l = bytes}};
    for (size_t pass = 0; valid && pass < 2; ++pass) {
        jint attempts = (*env)->CallStaticIntMethodA(env, loader, run, input);
        valid = !(*env)->ExceptionCheck(env) && attempts == 3;
    }
    (*env)->DeleteLocalRef(env, bytes);
    (*env)->DeleteLocalRef(env, loader);
    return valid;
}


static int fixed_rust_placement(JNIEnv *env) {
    jclass type = (*env)->DefineClass(env, "morecore/bridgefixture/FixedPlacementRequest",
                                      NULL, owned_placement, (jsize)sizeof owned_placement);
    if (type == NULL) {
        return 0;
    }
    jmethodID construct = (*env)->GetMethodID(env, type, "<init>", "(IIII)V");
    if (construct == NULL) goto reject;
    jmethodID decide = (*env)->GetMethodID(env, type, "scopeDecision", "(II)I");
    if (decide == NULL) goto reject;
    const char *names[] = {"x", "y", "z", "dimension"};
    jmethodID getters[4];
    for (size_t field = 0; field < 4; ++field) {
        getters[field] = (*env)->GetMethodID(env, type, names[field], "()I");
        if (getters[field] == NULL) goto reject;
    }
    // Pos, dimension, owning chunk, expected policy result; no game state.
    const jint cases[][7] = {
        {-17, -64, -16, 0, -2, -1, 0},
        {-16, -64, -16, 0, -2, -1, 3},
        {-1, 319, 15, 0, -1, 0, 0},
        {-1, 320, 15, 0, -1, 0, 2},
        {-1, -65, 15, 0, -1, 0, 2},
        {15, 255, 15, 1, 0, 0, 0},
        {15, 256, 15, 1, 0, 0, 2},
        {16, 64, 15, 2, 0, 0, 3},
        {16, -1, 15, 2, 1, 0, 2},
        {16, 64, 15, -1, 1, 0, 1},
        {29999999, 64, -29999999, 2, 1874999, -1875000, 0},
        {INT32_MIN, 64, 15, 2, 1, 0, 4},
    };
    for (size_t i = 0; i < sizeof cases / sizeof *cases; ++i) {
        const jint *row = cases[i];
        jvalue fields[] = {{.i = row[0]}, {.i = row[1]}, {.i = row[2]}, {.i = row[3]}};
        jobject request = (*env)->NewObjectA(env, type, construct, fields);
        if (request == NULL) goto reject;
        jvalue target[] = {{.i = row[4]}, {.i = row[5]}};
        jint from_java = (*env)->CallIntMethodA(env, request, decide, target);
        int valid = !(*env)->ExceptionCheck(env);
        jint read[4] = {0};
        for (size_t field = 0; valid && field < 4; ++field) {
            read[field] = (*env)->CallIntMethodA(env, request, getters[field], NULL);
            valid = !(*env)->ExceptionCheck(env) && read[field] == row[field];
        }
        (*env)->DeleteLocalRef(env, request);
        if (!valid || from_java != row[6] ||
            morecore_fixture_placement_scope(read[0], read[1], read[2], read[3], row[4], row[5]) != from_java) {
            goto reject;
        }
    }
    (*env)->DeleteLocalRef(env, type);
    return 1;
reject:
    (*env)->DeleteLocalRef(env, type);
    return 0;
}


static int fixed_rust_decision(JNIEnv *env, jclass fixture) {
    jmethodID callback = (*env)->GetStaticMethodID(env, fixture, "placementDecision", "(I)I");
    if (callback == NULL) {
        return 0;
    }
    jclass expected_exception = (*env)->FindClass(env, "java/lang/IllegalStateException");
    if (expected_exception == NULL) {
        return 0;
    }
    const int32_t expected[] = {0, 1, 3, 2, 0};
    size_t count = sizeof expected / sizeof *expected;
    int valid = 1;
    for (size_t i = 0; i < count; ++i) {
        jvalue input[] = {{.i = (jint)i}};
        jint raw = (*env)->CallStaticIntMethodA(env, fixture, callback, input);
        int32_t status = 0;
        if ((*env)->ExceptionCheck(env)) {
            status = 1;
            int was_expected = take_expected_exception(env, expected_exception);
            valid = i == 3 && was_expected;
            // An exceptional call has no usable raw value. Deliberately pass
            // the allow code as a placeholder to prove status takes precedence.
            raw = 0;
        } else if (i == 3) {
            valid = 0;
        }
        if (!valid || morecore_fixture_classify_decision(status, raw) != expected[i]) {
            valid = 0;
            break;
        }
    }
    (*env)->DeleteLocalRef(env, expected_exception);
    return valid && !(*env)->ExceptionCheck(env);
}
#endif

static int fixed_callback(JavaVM *vm, JNIEnv *env) {
    /* Exactly the repository-owned fixture compiled by the runner; no runtime classpath. */
    jclass fixture = (*env)->DefineClass(env, "morecore/bridgefixture/FixedJniCallback",
                                        NULL, owned_fixture, (jsize)sizeof owned_fixture);
    if (fixture == NULL) {
        return 0;
    }
    jmethodID advance = (*env)->GetStaticMethodID(env, fixture, "advance", "(II)I");
    if (advance == NULL) {
        (*env)->DeleteLocalRef(env, fixture);
        return 0;
    }
    jint started = (*env)->CallStaticIntMethod(env, fixture, advance, (jint)0, (jint)3);
    if ((*env)->ExceptionCheck(env) || started != 3) {
        (*env)->DeleteLocalRef(env, fixture);
        return 0;
    }
    (void)(*env)->CallStaticIntMethod(env, fixture, advance, (jint)0, (jint)9);
    jthrowable thrown = (*env)->ExceptionOccurred(env);
    if (thrown == NULL) {
        (*env)->DeleteLocalRef(env, fixture);
        return 0;
    }
    (*env)->ExceptionClear(env);
    jclass expected = (*env)->FindClass(env, "java/lang/IllegalStateException");
    int right_exception = expected != NULL && (*env)->IsInstanceOf(env, thrown, expected);
    if (expected != NULL) {
        (*env)->DeleteLocalRef(env, expected);
    }
    (*env)->DeleteLocalRef(env, thrown);
    if (!right_exception) {
        (*env)->DeleteLocalRef(env, fixture);
        return 0;
    }
    jint finished = (*env)->CallStaticIntMethod(env, fixture, advance, (jint)3, (jint)8);
    int ok = !(*env)->ExceptionCheck(env) && finished == 8 && fixed_upcall(env, fixture) && fixed_thread(vm, env, fixture, advance);
#ifdef MC_JNI_RUST_DECISION_FIXTURE
    ok = ok && fixed_rust_decision(env, fixture) && fixed_rust_placement(env) && fixed_owned_archive(env) && fixed_owned_dependency(env) && fixed_foreign_call(env);
#endif
    (*env)->DeleteLocalRef(env, fixture);
    return ok;
}
#else
static int fixed_callback(JavaVM *vm, JNIEnv *env) {
    (void)vm;
    (void)env;
    return 0;
}
#endif

int main(int argc, char **argv) {
    int callback = argc == 3 && strcmp(argv[2], "--fixture") == 0;
    if ((argc != 2 && !callback) || argv[1][0] != '/') {
        fputs("Usage: jni_invocation_probe /trusted/jdk/lib/server/libjvm.so [--fixture]\n", stderr);
        return 2;
    }
    void *lib = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL);
    if (lib == NULL) {
        fputs("Could not load the trusted JVM library.\n", stderr);
        return 1;
    }
    void *create_symbol = dlsym(lib, "JNI_CreateJavaVM");
    void *list_symbol = dlsym(lib, "JNI_GetCreatedJavaVMs");
    if (create_symbol == NULL || list_symbol == NULL) {
        fputs("JVM Invocation API exports are missing.\n", stderr);
        dlclose(lib);
        return 1;
    }
    create_vm create;
    list_vms list;
    /* POSIX dlsym results have the same representation as native function pointers here. */
    _Static_assert(sizeof create == sizeof create_symbol, "unexpected function pointer layout");
    _Static_assert(sizeof list == sizeof list_symbol, "unexpected function pointer layout");
    memcpy(&create, &create_symbol, sizeof create);
    memcpy(&list, &list_symbol, sizeof list);

    JavaVM *seen = NULL;
    jsize before = -1;
    if (list(&seen, 1, &before) != JNI_OK || before != 0) {
        fputs("Unexpected live JVM before the isolated probe.\n", stderr);
        return 1;
    }

    char perf[] = "-XX:-UsePerfData";
    char sharing[] = "-Xshare:off";
    char classpath[] = "-Djava.class.path=";
#ifdef MC_JNI_RUST_DECISION_FIXTURE
    char native_access[] = "--enable-native-access=ALL-UNNAMED";
#endif
    JavaVMOption options[] = {
        {.optionString = perf}, {.optionString = sharing}, {.optionString = classpath},
#ifdef MC_JNI_RUST_DECISION_FIXTURE
        {.optionString = native_access},
#endif
    };
    JavaVMInitArgs requested = {
        .version = JNI_VERSION_24,
        .nOptions = (jint)(sizeof options / sizeof options[0]),
        .options = options,
        .ignoreUnrecognized = JNI_FALSE,
    };
    JavaVM *vm = NULL;
    void *raw_env = NULL;
    if (create(&vm, &raw_env, &requested) != JNI_OK || vm == NULL) {
        fputs("JNI_CreateJavaVM did not start a VM.\n", stderr);
        return 1;
    }
    /* Leave this JDK loaded until process exit, including error paths. */
    JNIEnv *env = raw_env;
    jint interface_version = env == NULL ? 0 : (*env)->GetVersion(env);
    jsize live = -1;
    seen = NULL;
    int live_ok = list(&seen, 1, &live) == JNI_OK && live == 1 && seen == vm;
    int callback_ok = !callback || (env != NULL && fixed_callback(vm, env));
    if (env != NULL && (*env)->ExceptionCheck(env)) {
        (*env)->ExceptionClear(env);
        callback_ok = 0;
    }
    jint destroyed = (*vm)->DestroyJavaVM(vm);
    if (destroyed != JNI_OK) {
        fputs("DestroyJavaVM did not finish.\n", stderr);
        return 1;
    }
    jsize after = -1;
    seen = NULL;
    if (!live_ok || interface_version < JNI_VERSION_24 ||
        list(&seen, 1, &after) != JNI_OK || after != 0) {
        fputs("Unexpected JVM count or old native JNI interface.\n", stderr);
        return 1;
    }
    if (!callback_ok) {
        fputs("Fixed JNI callback failed; the isolated JVM shut down.\n", stderr);
        return 1;
    }
    printf("JNI invocation: %d -> %d -> %d; interface 0x%08" PRIx32 "\n",
           before, live, after, (uint32_t)interface_version);
    if (callback) {
        puts("JNI fixture: phase 0 -> 3 -> 8; invalid transition exception caught and cleared");
        puts("JNI owned upcall: 0,75,86,0; 4 calls; unregistered");
        puts("JNI worker attachment: detached -> attached -> detached; exception cleared before phase 8 -> 13 -> 21");
#ifdef MC_JNI_RUST_DECISION_FIXTURE
        puts("JNI Rust decision: allow, cancel, invalid, exception, allow after clear");
        puts("JNI Rust request: 12 exact immutable coordinate objects and scope decisions");
        puts("Java FFM: Rust lease scopes, callback exception cleanup, revocation and fresh budget");
        puts("JNI owned archive: two isolated runs; load-enable-stop, failed-enable-abort, clean reload");
        puts("JNI owned archive scope: private resource isolated; callback context restored on success and failure");
        puts("JNI owned dependency: missing preflight, joined/isolated classpaths, provider/consumer cleanup and reload");
#endif
    }
    return 0;
}
