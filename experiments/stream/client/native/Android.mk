LOCAL_PATH := $(call my-dir)
OPUS := $(LOCAL_PATH)/../app/build/opus
include $(OPUS)/celt_sources.mk
include $(OPUS)/silk_sources.mk
include $(OPUS)/opus_sources.mk
include $(CLEAR_VARS)
LOCAL_MODULE := streamopus
LOCAL_C_INCLUDES := $(OPUS) $(OPUS)/include $(OPUS)/celt $(OPUS)/silk $(OPUS)/silk/float
LOCAL_SRC_FILES := opus_input.c $(addprefix ../app/build/opus/,$(OPUS_SOURCES) $(OPUS_SOURCES_FLOAT) $(CELT_SOURCES) $(SILK_SOURCES) $(SILK_SOURCES_FLOAT))
LOCAL_CFLAGS := -O3 -DOPUS_BUILD -DHAVE_LRINTF -DHAVE_LRINT -DUSE_ALLOCA -DHAVE_ALLOCA_H -fvisibility=hidden
LOCAL_LDLIBS := -lm
include $(BUILD_SHARED_LIBRARY)

include $(CLEAR_VARS)
LOCAL_MODULE := streamaudio
LOCAL_SRC_FILES := audio.c datagrams.c
LOCAL_CFLAGS := -std=c11 -O2 -Wall -Wextra -Wno-unused-parameter
LOCAL_LDLIBS := -laaudio
include $(BUILD_SHARED_LIBRARY)
