/* Windows native presentation only. Copied with the GS picture, never a guest pointer. */
#ifndef DHD_DLSS_CAMERA_H
#define DHD_DLSS_CAMERA_H
#include <stdint.h>
struct Gs;
typedef struct {
    float neg_position[3], right[3], down[3], forward[3];
    float fx, fy, cx, cy, depth_a, depth_b;
} DhdCamera;

int dhd_dlss_active(void);
DhdCamera host_dlss_camera(void);
void gs_native_camera(struct Gs *g, const DhdCamera *camera);
void dhd_dlss_camera_submit(uint64_t serial, const DhdCamera *camera);
#endif
