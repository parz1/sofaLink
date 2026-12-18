#include <jni.h>
#include <stdint.h>
#include <opus.h>

JNIEXPORT jlong JNICALL Java_dev_livingroom_streamlab_OpusInput_create(JNIEnv *env, jclass cls) {
    int error;
    OpusDecoder *decoder = opus_decoder_create(48000, 2, &error);
    return error == OPUS_OK ? (jlong)(intptr_t)decoder : 0;
}

JNIEXPORT jint JNICALL Java_dev_livingroom_streamlab_OpusInput_unpack(JNIEnv *env, jclass cls,
        jlong handle, jbyteArray buffer, jint length, jint frames) {
    unsigned char packet[120];
    opus_int16 output[480 * 2];
    if (!handle || (frames != 240 && frames != 480) || length != frames/4 ||
            (*env)->GetArrayLength(env, buffer) < frames*4) return OPUS_BAD_ARG;
    (*env)->GetByteArrayRegion(env, buffer, 0, length, (jbyte*)packet);
    int n = opus_decode((OpusDecoder*)(intptr_t)handle, packet, length, output, frames, 0);
    if (n == frames) (*env)->SetByteArrayRegion(env, buffer, 0, frames * 4, (jbyte*)output);
    return n;
}

JNIEXPORT void JNICALL Java_dev_livingroom_streamlab_OpusInput_destroy(JNIEnv *env, jclass cls, jlong handle) {
    if (handle) opus_decoder_destroy((OpusDecoder*)(intptr_t)handle);
}
