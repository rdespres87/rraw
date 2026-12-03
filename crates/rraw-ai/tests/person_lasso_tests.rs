use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;

use rraw_ai::{
    process_sam_request, rasterize_lasso_polygon, sample_lasso_polygon, CoreMlPersonSegmenter,
    CoreMlSamSegmenter, PersonSegmenter, SamAsyncRequest,
};
use rraw_core::{PersonRegion, PhotoId, SamPointPrompt, Stage0Epoch, Stage0Token};

#[test]
fn test_person_segmenter_five_regions_bounded() -> Result<(), Box<dyn std::error::Error>> {
    let w = 16;
    let h = 16;
    let mut rgb = vec![[0.1_f32, 0.1, 0.2]; w * h];
    for y in 2..8 {
        for x in 5..11 {
            rgb[y * w + x] = [0.75, 0.50, 0.35];
        }
    }
    let seg = CoreMlPersonSegmenter::new();
    let masks = seg.segment_person_rgb(&rgb, w, h)?;
    assert_eq!(masks.width, w);
    assert_eq!(masks.height, h);
    for region in PersonRegion::ALL {
        let slice = masks.map_for(region);
        assert_eq!(slice.len(), w * h);
        assert!(slice.iter().all(|&v| (0.0..=1.0).contains(&v)));
    }
    let face_center = masks.sample_bilinear(PersonRegion::Face, 0.5, 0.3, false, 0.35);
    let face_inv = masks.sample_bilinear(PersonRegion::Face, 0.5, 0.3, true, 0.35);
    assert!((face_center + face_inv - 1.0).abs() < 1e-5);
    Ok(())
}

#[test]
fn test_lasso_polygon_inside_outside_and_invert() {
    let square = [[0.25_f32, 0.25], [0.75, 0.25], [0.75, 0.75], [0.25, 0.75]];
    let center = sample_lasso_polygon(&square, 0.5, 0.5, 0.1, false);
    let outside = sample_lasso_polygon(&square, 0.05, 0.05, 0.1, false);
    let center_inv = sample_lasso_polygon(&square, 0.5, 0.5, 0.1, true);
    assert!(center > 0.99);
    assert!(outside < 0.01);
    assert!(center_inv < 0.01);

    let grid = rasterize_lasso_polygon(&square, 8, 8, 0.1, false);
    assert_eq!(grid.len(), 64);
    assert!(grid[3 * 8 + 3] > 0.9);
    assert!(grid[0] < 0.1);
}

#[test]
fn test_sam_stage0_epoch_cancellation_drops_stale_results() -> Result<(), Box<dyn std::error::Error>>
{
    let active_epoch = AtomicU64::new(1);
    let active_photo = PhotoId(10);
    let segmenter = CoreMlSamSegmenter::new();
    let (tx, rx) = mpsc::channel();

    let stale_req = SamAsyncRequest {
        rgb: vec![[0.5, 0.4, 0.3]; 16],
        width: 4,
        height: 4,
        prompts: vec![SamPointPrompt {
            x: 0.5,
            y: 0.5,
            positive: true,
        }],
        lasso_points: Vec::new(),
        token: Stage0Token {
            photo_id: active_photo,
            epoch: Stage0Epoch(1),
        },
    };

    // Simulate rapid photo / epoch advance before inference starts
    active_epoch.store(2, Ordering::SeqCst);
    let sent = process_sam_request(
        &segmenter,
        stale_req,
        || Stage0Token {
            photo_id: active_photo,
            epoch: Stage0Epoch(active_epoch.load(Ordering::SeqCst)),
        },
        &tx,
    );
    assert!(!sent);
    assert!(rx.try_recv().is_err());

    // Current epoch succeeds and sends through channel
    let current_req = SamAsyncRequest {
        rgb: vec![[0.5, 0.4, 0.3]; 16],
        width: 4,
        height: 4,
        prompts: vec![SamPointPrompt {
            x: 0.5,
            y: 0.5,
            positive: true,
        }],
        lasso_points: Vec::new(),
        token: Stage0Token {
            photo_id: active_photo,
            epoch: Stage0Epoch(2),
        },
    };
    let sent_ok = process_sam_request(
        &segmenter,
        current_req,
        || Stage0Token {
            photo_id: active_photo,
            epoch: Stage0Epoch(active_epoch.load(Ordering::SeqCst)),
        },
        &tx,
    );
    assert!(sent_ok);
    let res = rx.try_recv()?;
    assert_eq!(res.token.epoch, Stage0Epoch(2));
    assert_eq!(res.probabilities.len(), 16);
    Ok(())
}

#[test]
fn test_aabb_rasterize_matches_sample_lasso_polygon_for_concave_and_inverted() {
    let concave = [
        [0.15_f32, 0.15],
        [0.75, 0.15],
        [0.75, 0.75],
        [0.50, 0.45],
        [0.15, 0.75],
    ];
    let w = 48_usize;
    let h = 48_usize;
    for invert in [false, true] {
        let grid = rasterize_lasso_polygon(&concave, w, h, 0.15, invert);
        for y in 0..h {
            let v = (y as f32 + 0.5) / h as f32;
            for x in 0..w {
                let u = (x as f32 + 0.5) / w as f32;
                let expected = sample_lasso_polygon(&concave, u, v, 0.15, invert);
                let actual = grid[y * w + x];
                assert!(
                    (actual - expected).abs() < 1e-5,
                    "Mismatch at ({x},{y}) invert={invert}: actual={actual}, expected={expected}"
                );
            }
        }
    }
}
