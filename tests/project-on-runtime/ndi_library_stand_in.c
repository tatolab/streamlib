// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

// A stand-in for the sending half of NDI's library: one receiver is always connected, and each
// picture is written to `$NDI_STAND_IN_DIRECTORY`, read only once the next call lets go of it.

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef struct {
    const char *ndi_name;
    const char *url_address;
} source_t;

typedef struct {
    const char *ndi_name;
    const char *groups;
    bool clock_video;
    bool clock_audio;
} sender_settings_t;

typedef struct {
    int width;
    int height;
    uint32_t four_character_code;
    int frame_rate_numerator;
    int frame_rate_denominator;
    float picture_aspect_ratio;
    int frame_format;
    int64_t timecode;
    const uint8_t *rows;
    int bytes_per_row;
    const char *metadata;
    int64_t timestamp;
} video_frame_t;

static char source_name[256];
static source_t source = {source_name, NULL};
static video_frame_t being_read;
static int pictures_written;

static FILE *opened(const char *name) {
    char path[4096];
    snprintf(path, sizeof path, "%s/%s", getenv("NDI_STAND_IN_DIRECTORY"), name);
    return fopen(path, "wb");
}

static void write_the_picture_being_read(void) {
    if (being_read.rows == NULL) {
        return;
    }
    char name[64];
    snprintf(name, sizeof name, "picture-%d.uyvy", pictures_written);
    FILE *picture = opened(name);
    for (int row = 0; row < being_read.height; row++) {
        fwrite(being_read.rows + (size_t)row * being_read.bytes_per_row, 1, 2 * being_read.width, picture);
    }
    fclose(picture);
    snprintf(name, sizeof name, "picture-%d.txt", pictures_written);
    FILE *facts = opened(name);
    fprintf(facts, "%d %d %d/%d %.4s\n%s", being_read.width, being_read.height,
            being_read.frame_rate_numerator, being_read.frame_rate_denominator,
            (const char *)&being_read.four_character_code, being_read.metadata);
    fclose(facts);
    pictures_written++;
    being_read.rows = NULL;
}

bool NDIlib_initialize(void) { return true; }

const char *NDIlib_version(void) { return "stand-in"; }

void *NDIlib_send_create(const sender_settings_t *settings) {
    snprintf(source_name, sizeof source_name, "MACHINE (%s)", settings->ndi_name);
    return &source;
}

const source_t *NDIlib_send_get_source_name(void *sender) { return sender; }

int NDIlib_send_get_no_connections(void *sender, uint32_t timeout_ms) { return 1; }

void NDIlib_send_send_video_async_v2(void *sender, const video_frame_t *picture) {
    write_the_picture_being_read();
    if (picture != NULL && pictures_written < 40) {
        being_read = *picture;
    }
}

void NDIlib_send_destroy(void *sender) {
    FILE *destroyed = opened("destroyed");
    fclose(destroyed);
}
