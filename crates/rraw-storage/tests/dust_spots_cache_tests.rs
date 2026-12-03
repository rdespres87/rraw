use rraw_storage::{format_dust_series_key, DustSpotRecord, SqliteDamIndex};
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Result<Self, std::io::Error> {
        let path =
            std::env::temp_dir().join(format!("rraw_dust_test_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn dust_spots_cache_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new("cache_roundtrip")?;
    let dam = SqliteDamIndex::open_session_database(dir.path())?;
    let db_path = SqliteDamIndex::session_db_path(dir.path());
    assert!(db_path.exists());

    let key = format_dust_series_key("SN-9981", 16.0);
    assert_eq!(key, "SN-9981:f16.0");

    let spots = vec![
        DustSpotRecord {
            series_key: key.clone(),
            x: 0.25,
            y: 0.35,
            radius: 0.02,
            confidence: 0.8,
        },
        DustSpotRecord {
            series_key: key.clone(),
            x: 0.70,
            y: 0.60,
            radius: 0.03,
            confidence: 0.95,
        },
    ];
    dam.upsert_dust_spots(&key, &spots)?;

    let queried = dam.query_dust_spots(&key)?;
    assert_eq!(queried.len(), 2);
    assert!((queried[0].confidence - 0.95).abs() < 1e-5);
    assert!((queried[1].confidence - 0.8).abs() < 1e-5);

    let replacement = vec![DustSpotRecord {
        series_key: key.clone(),
        x: 0.50,
        y: 0.55,
        radius: 0.025,
        confidence: 0.7,
    }];
    dam.upsert_dust_spots(&key, &replacement)?;
    let queried2 = dam.query_dust_spots(&key)?;
    assert_eq!(queried2.len(), 1);
    assert!((queried2[0].x - 0.50).abs() < 1e-5);

    let cleared = dam.clear_dust_spots(&key)?;
    assert_eq!(cleared, 1);
    assert!(dam.query_dust_spots(&key)?.is_empty());

    Ok(())
}
