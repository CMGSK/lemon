/*
 * Feeds an elementary stream through ffmpeg_vaapi_decoder.c and checks that
 * every frame comes back from the GPU at the expected size. Built and run by
 * check.sh next to this file; not part of the webrtc-sys build.
 *
 * usage: vaapi_decode_check <h264|h265|vp9|av1> <file> <width> <height> <frames>
 *   h264/h265: Annex B with an access unit delimiter before every frame
 *   vp9/av1:   IVF
 */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "../ffmpeg_vaapi_decoder.h"

static unsigned char* read_file(const char* path, size_t* size) {
  FILE* f = fopen(path, "rb");
  if (!f)
    return NULL;
  fseek(f, 0, SEEK_END);
  *size = (size_t)ftell(f);
  fseek(f, 0, SEEK_SET);
  unsigned char* data = malloc(*size);
  if (data && fread(data, 1, *size, f) != *size) {
    free(data);
    data = NULL;
  }
  fclose(f);
  return data;
}

static unsigned le32(const unsigned char* p) {
  return p[0] | p[1] << 8 | p[2] << 16 | (unsigned)p[3] << 24;
}

/* Offset of the next access unit delimiter's start code at or after pos. */
static size_t next_aud(const unsigned char* d, size_t size, size_t pos, int hevc) {
  for (size_t i = pos; i + 3 < size; i++) {
    if (d[i] || d[i + 1] || d[i + 2] != 1)
      continue;
    int type = hevc ? (d[i + 3] >> 1) & 0x3f : d[i + 3] & 0x1f;
    if (type == (hevc ? 35 : 9))
      return i > 0 && d[i - 1] == 0 ? i - 1 : i;
  }
  return size;
}

static int decoded, errors;
static int want_width, want_height;

static int drain(lk_vaapi_decoder* decoder) {
  lk_vaapi_frame frame;
  lk_vaapi_status status;
  while ((status = lk_vaapi_decoder_receive(decoder, &frame)) == LK_VAAPI_OK) {
    if (frame.width != want_width || frame.height != want_height ||
        !frame.y || !frame.uv) {
      fprintf(stderr, "frame %d: got %dx%d\n", decoded, frame.width, frame.height);
      errors++;
    }
    if (frame.pts != decoded) {
      fprintf(stderr, "frame %d: pts %lld\n", decoded, (long long)frame.pts);
      errors++;
    }
    decoded++;
  }
  return status == LK_VAAPI_AGAIN ? 0 : status;
}

int main(int argc, char** argv) {
  if (argc != 6) {
    fprintf(stderr, "usage: %s <h264|h265|vp9|av1> <file> <w> <h> <frames>\n", argv[0]);
    return 2;
  }
  const char* name = argv[1];
  lk_vaapi_codec codec = !strcmp(name, "h264")   ? LK_VAAPI_CODEC_H264
                         : !strcmp(name, "h265") ? LK_VAAPI_CODEC_H265
                         : !strcmp(name, "vp9")  ? LK_VAAPI_CODEC_VP9
                                                 : LK_VAAPI_CODEC_AV1;
  want_width = atoi(argv[3]);
  want_height = atoi(argv[4]);
  int want_frames = atoi(argv[5]);

  unsigned profiles = lk_vaapi_probe();
  printf("probe: profiles=0x%x (%s)\n", profiles, lk_vaapi_description());

  size_t size;
  unsigned char* data = read_file(argv[2], &size);
  if (!data) {
    perror(argv[2]);
    return 1;
  }

  lk_vaapi_decoder* decoder = lk_vaapi_decoder_create(codec);
  if (!decoder) {
    printf("%s: no VA-API decoder\n", name);
    return 1;
  }

  struct timespec start, end;
  clock_gettime(CLOCK_MONOTONIC, &start);
  int sent = 0;
  int status = 0;
  if (codec == LK_VAAPI_CODEC_VP9 || codec == LK_VAAPI_CODEC_AV1) {
    size_t pos = data[6] | data[7] << 8; /* IVF header length */
    while (!status && pos + 12 <= size) {
      size_t frame_size = le32(data + pos);
      pos += 12;
      status = lk_vaapi_decoder_send(decoder, data + pos, frame_size, sent++);
      if (!status)
        status = drain(decoder);
      pos += frame_size;
    }
  } else {
    int hevc = codec == LK_VAAPI_CODEC_H265;
    size_t pos = next_aud(data, size, 0, hevc);
    while (!status && pos < size) {
      size_t next = next_aud(data, size, pos + 4, hevc);
      status = lk_vaapi_decoder_send(decoder, data + pos, next - pos, sent++);
      if (!status)
        status = drain(decoder);
      pos = next;
    }
  }
  clock_gettime(CLOCK_MONOTONIC, &end);
  double ms = (end.tv_sec - start.tv_sec) * 1e3 + (end.tv_nsec - start.tv_nsec) / 1e6;

  lk_vaapi_decoder_destroy(decoder);
  free(data);

  int ok = !status && !errors && decoded == want_frames;
  printf("%s: sent %d, decoded %d frames of %dx%d on the GPU in %.1f ms, status %d: %s\n",
         name, sent, decoded, want_width, want_height, ms, status, ok ? "OK" : "FAIL");
  return ok ? 0 : 1;
}
