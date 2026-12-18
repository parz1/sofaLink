#define _GNU_SOURCE
#include <jni.h>
#include <errno.h>
#include <poll.h>
#include <sys/socket.h>
#include <stdint.h>

enum { BATCH = 16, STRIDE = 1204 };

/* The socket is connected to the session's host. Java owns its duplicated fd.
 * Read only currently available packets. Never wait to fill a batch. */
JNIEXPORT jint JNICALL Java_dev_livingroom_streamlab_DatagramBatch_receive(
        JNIEnv *env, jclass cls, jint fd, jobject buffer) {
    uint8_t *bytes = (*env)->GetDirectBufferAddress(env, buffer);
    if (!bytes || (*env)->GetDirectBufferCapacity(env, buffer) < BATCH*STRIDE) return -EINVAL;
    struct pollfd wait = {.fd = fd, .events = POLLIN};
    int ready = poll(&wait, 1, 3);
    if (ready < 0) return errno == EINTR ? 0 : -errno;
    if (!ready) return 0;
    struct mmsghdr messages[BATCH] = {0};
    struct iovec vec[BATCH];
    for (int i=0; i<BATCH; i++) {
        vec[i].iov_base = bytes + i*STRIDE + 2;
        vec[i].iov_len = STRIDE - 2;
        messages[i].msg_hdr.msg_iov = &vec[i];
        messages[i].msg_hdr.msg_iovlen = 1;
    }
    int count = recvmmsg(fd, messages, BATCH, MSG_DONTWAIT, NULL);
    if (count < 0) return errno == EAGAIN || errno == EINTR ? 0 : -errno;
    for (int i=0; i<count; i++) {
        bytes[i*STRIDE] = messages[i].msg_len >> 8;
        bytes[i*STRIDE+1] = messages[i].msg_len;
    }
    return count;
}
