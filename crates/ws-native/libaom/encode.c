// One photo through libaom. C and not Rust, because the settings of libaom are
// a structure of 900 bytes that only its own header describes. It reads no
// file: src/libaom.rs checks each length before it calls.

#include <stddef.h>
#include <stdint.h>
#include <string.h>

#include <aom/aom_encoder.h>
#include <aom/aomcx.h>

#ifdef __APPLE__
#include <pthread/qos.h>
#elif !defined(__wasm__)
#include <sys/resource.h>
#endif

// What was measured for the web and for the phones: docs/decisions/0017, section 5.
#ifdef __wasm__
enum { SPEED = 9, LEVEL = 14 };
#else
enum { SPEED = 8, LEVEL = 15 };
#endif

// Behind everything that somebody waits for. On Linux the number is that of this
// thread, and the threads it starts inherit it: 10 is Android's own for work in
// the background. On iOS the threads that libaom starts get the default class,
// which is still behind the one that draws. A browser lets nobody choose.
static void step_back(void) {
#ifdef __APPLE__
  pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0);
#elif !defined(__wasm__)
  setpriority(PRIO_PROCESS, 0, 10);
#endif
}

// Adds what the encoder has ready to `out`. Returns 0 if it does not fit.
static int collect(aom_codec_ctx_t *codec, uint8_t *out, size_t room, size_t *written) {
  aom_codec_iter_t at = NULL;
  const aom_codec_cx_pkt_t *packet;
  while ((packet = aom_codec_get_cx_data(codec, &at)) != NULL) {
    if (packet->kind != AOM_CODEC_CX_FRAME_PKT) continue;
    if (packet->data.frame.sz > room - *written) return 0;
    memcpy(out + *written, packet->data.frame.buf, packet->data.frame.sz);
    *written += packet->data.frame.sz;
  }
  return 1;
}

size_t ws_photo_encode(const uint8_t *planes, unsigned width, unsigned height, int threads,
                       uint8_t *out, size_t room) {
  aom_codec_enc_cfg_t settings;
  aom_codec_ctx_t codec;
  aom_image_t image;
  size_t written = 0;
  const size_t bright = (size_t)width * height;
  const unsigned across = width / 2 + width % 2;
  const size_t colour = (size_t)across * (height / 2 + height % 2);

  step_back();
  // One picture of 8 bits and 4:2:0 in one pass are the defaults of this usage.
  if (aom_codec_enc_config_default(aom_codec_av1_cx(), &settings, AOM_USAGE_ALL_INTRA)) return 0;
  settings.g_w = width;
  settings.g_h = height;
  settings.g_limit = 1;
  settings.g_threads = (unsigned)threads;
  settings.rc_end_usage = AOM_Q;
  if (aom_codec_enc_init(&codec, aom_codec_av1_cx(), &settings, 0)) return 0;

  // By hand and not with aom_img_wrap, which would want rows of an even length.
  memset(&image, 0, sizeof(image));
  image.fmt = AOM_IMG_FMT_I420;
  image.cp = AOM_CICP_CP_UNSPECIFIED;
  image.tc = AOM_CICP_TC_UNSPECIFIED;
  image.mc = AOM_CICP_MC_UNSPECIFIED;
  image.w = image.d_w = image.r_w = width;
  image.h = image.d_h = image.r_h = height;
  image.x_chroma_shift = image.y_chroma_shift = 1;
  image.bps = 12;
  image.bit_depth = 8;
  image.range = AOM_CR_FULL_RANGE;
  // libaom only reads from them.
  image.planes[AOM_PLANE_Y] = (uint8_t *)planes;
  image.planes[AOM_PLANE_U] = (uint8_t *)planes + bright;
  image.planes[AOM_PLANE_V] = (uint8_t *)planes + bright + colour;
  image.stride[AOM_PLANE_Y] = (int)width;
  image.stride[AOM_PLANE_U] = image.stride[AOM_PLANE_V] = (int)across;

  const int done =
      !aom_codec_control(&codec, AOME_SET_CPUUSED, SPEED) &&
      // The tuning sets a level of its own for some things, so it comes first.
      !aom_codec_control(&codec, AOME_SET_TUNING, AOM_TUNE_IQ) &&
      !aom_codec_control(&codec, AOME_SET_CQ_LEVEL, LEVEL) &&
      !aom_codec_control(&codec, AV1E_SET_COLOR_RANGE, AOM_CR_FULL_RANGE) &&
      !aom_codec_encode(&codec, &image, 0, 1, 0) && collect(&codec, out, room, &written) &&
      !aom_codec_encode(&codec, NULL, 0, 0, 0) && collect(&codec, out, room, &written);
  return aom_codec_destroy(&codec) || !done ? 0 : written;
}
