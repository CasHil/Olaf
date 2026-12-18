// Olaf: Overly Lightweight Acoustic Fingerprinting
// Copyright (C) 2019-2025  Joren Six

// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.

// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU Affero General Public License for more details.

// You should have received a copy of the GNU Affero General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

// The audio path of targets/ESP32/esp32_inmp441_olaf/esp32_inmp441_olaf.ino,
// compiled for the host: setup_olaf, process_audio_block and the sample loop
// are copied from the sketch. The microphone is replaced by signed 16-bit
// little-endian samples on standard input, Serial by standard output.
// rust/bench/esp32_check.sh compares it with the Rust Listener.

#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <stdbool.h>
#include <assert.h>

#include "pffft.h"
#include "olaf_config.h"
#include "olaf_window.h"
#include "olaf_db.h"
#include "olaf_features_storage.h"
#include "olaf_fp_matcher.h"

uint16_t gain_factor = 40;
#define bufferLen 64
uint8_t sBuffer[bufferLen*2];

float * audio_block;
size_t audio_sample_index;
PFFFT_Setup *fftSetup;
float *fft_in;
float *fft_out;
const float* window;
Olaf_Config *config;
Olaf_DB* db;
Olaf_FP_Matcher *fp_matcher;
static Olaf_Feature_Stream storage;
static Olaf_Feature_Reader input;
static Olaf_Features *features;

void olaf_fp_matcher_callback_esp32(int matchCount, float queryStart, float queryStop, const char* path, uint32_t matchIdentifier, float referenceStart, float referenceStop) {
  printf("%d, %.2f, %.2f, %s, %u, %.2f, %.2f\n", matchCount, queryStart, queryStop, path, matchIdentifier, referenceStart, referenceStop);
}

bool olaf_ready = false;
bool setup_olaf(void){
  config = olaf_config_esp_32();
  if(config == NULL) return false;
  features = olaf_features_init(&storage, config, &input);
  if(!features) return false;
  fftSetup = pffft_new_setup(config->audioBlockSize,PFFFT_REAL);
  fft_in = (float*) pffft_aligned_malloc(config->audioBlockSize*4);
  fft_out = (float*) pffft_aligned_malloc(config->audioBlockSize*4);
  audio_block = (float *) calloc(config->audioBlockSize,sizeof(float));
  if(fftSetup == NULL || fft_in == NULL || fft_out == NULL || audio_block == NULL) return false;
  db = olaf_db_new(NULL,true);
  if(db == NULL) return false;
  fp_matcher = olaf_fp_matcher_new(config,db,olaf_fp_matcher_callback_esp32);
  if(fp_matcher == NULL) return false;
  window = olaf_fft_window(config->audioBlockSize);
  audio_sample_index = config->audioBlockSize - config->audioStepSize;
  return true;
}

void process_audio_block(void){
  for(int i = 0 ; i <  config->audioBlockSize ; i++){
    fft_in[i] = audio_block[i] * window[i];
  }
  pffft_transform_ordered(fftSetup, fft_in, fft_out, 0, PFFFT_FORWARD);
  input.frames = fft_out;
  input.count = 1;
  Olaf_Feature_Batch batch;
  Olaf_Status status;
  while ((status = olaf_features_next(features, &batch)) == OLAF_READY) {
    if (batch.fingerprint_count) {
      Olaf_Fingerprints view = olaf_features_view(&batch);
      olaf_fp_matcher_match(fp_matcher, &view);
    }
  }
  if (status == OLAF_ERROR) olaf_ready = false;
}

int main(void){
  stderr = stdout;
  olaf_ready = setup_olaf();
  if(!olaf_ready) return 1;
  size_t step_size = config->audioStepSize;
  size_t block_size = config->audioBlockSize;
  size_t overlap_size = block_size - step_size;
  size_t bytesIn;
  while(olaf_ready && (bytesIn = fread(sBuffer, 1, bufferLen, stdin)) > 0){
    int16_t * sample_buffer = (int16_t *) sBuffer;
    int16_t samples_read = bytesIn / 2;
    for(size_t i = 0 ; i < (size_t) samples_read ; i++){
      sample_buffer[i] = gain_factor * sample_buffer[i];
      audio_block[audio_sample_index] = sample_buffer[i] / 32768.f;
      audio_sample_index++;
      if(audio_sample_index==block_size){
        process_audio_block();
        for(size_t j = 0; j < overlap_size ; j++){
          audio_block[j] = audio_block[j+step_size];
        }
        audio_sample_index=overlap_size;
      }
    }
  }
  return 0;
}
