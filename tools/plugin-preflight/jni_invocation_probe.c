/* Trusted Linux JDK only. This process neither loads plugins nor calls user classes. */
#include <dlfcn.h>
#include <inttypes.h>
#include <jni.h>
#include <stdio.h>
#include <string.h>

typedef jint (JNICALL *create_vm)(JavaVM **, void **, void *);
typedef jint (JNICALL *list_vms)(JavaVM **, jsize, jsize *);

#ifdef MC_JNI_CALLBACK_FIXTURE
#include "fixed_jni_fixture_bytes.h"

static int fixed_callback(JNIEnv *env) {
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
    int ok = !(*env)->ExceptionCheck(env) && finished == 8;
    (*env)->DeleteLocalRef(env, fixture);
    return ok;
}
#else
static int fixed_callback(JNIEnv *env) {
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
    JavaVMOption options[] = {{.optionString = perf}, {.optionString = sharing}, {.optionString = classpath}};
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
    int callback_ok = !callback || (env != NULL && fixed_callback(env));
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
    }
    return 0;
}
