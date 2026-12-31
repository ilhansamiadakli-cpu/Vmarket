    use super::*;
    use crate::domain::normalizer::fold_turkish_ascii;
    use chrono::Duration;
    use tempfile::tempdir;

    fn sample_profile(id: &str, label: &str, city: &str, district: &str, active: bool) -> LocationProfile {
        let now = now_rfc3339();
        LocationProfile {
            id: id.to_string(),
            label: label.to_string(),
            city: city.to_string(),
            district: district.to_string(),
            latitude: 40.9406,
            longitude: 40.2592,
            radius_km: 5.0,
            is_active: active,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    fn sample_store(id: &str, chain: MarketChain, profile_id: &str, updated_at: &str) -> Store {
        Store {
            id: id.to_string(),
            chain,
            branch_name: format!("{id} Sube"),
            address: None,
            latitude: Some(40.94),
            longitude: Some(40.26),
            location_profile_id: Some(profile_id.to_string()),
            source_adapter: "marketfiyati".to_string(),
            updated_at: updated_at.to_string(),
        }
    }

    fn sample_product(key: &str, title: &str) -> Product {
        let now = now_rfc3339();
        Product {
            product_key: key.to_string(),
            barcode: None,
            title: title.to_string(),
            brand: Some("Teksüt".to_string()),
            canonical_name: fold_turkish_ascii(title),
            canonical_category: Some("Peynir".to_string()),
            unit_type: UnitType::Gram,
            net_quantity: Some(700.0),
            pack_count: 1,
            image_url: None,
            source_adapter: "marketfiyati".to_string(),
            first_seen_at: now.clone(),
            updated_at: now,
        }
    }

    #[tokio::test]
    async fn enables_wal_mode_on_file_database() {
        let dir = tempdir().ok();
        let db_path = dir
            .as_ref()
            .map(|d| d.path().join("test.db"))
            .unwrap_or_default();
        let repo = SqliteRepository::open(&db_path).expect("db acilmali");
        let mode = repo.journal_mode().await.expect("journal_mode okunmali");
        assert_eq!(mode.to_ascii_lowercase(), "wal");
    }

    #[tokio::test]
    async fn enforces_single_active_location_profile() {
        let repo = SqliteRepository::open_in_memory().expect("db acilmali");
        let of = sample_profile("prof-of", "Trabzon / Of", "Trabzon", "Of", true);
        let andirin = sample_profile(
            "prof-andirin",
            "Kahramanmaraş / Andırın",
            "Kahramanmaraş",
            "Andırın",
            true,
        );

        repo.upsert_location_profile(of).await.expect("of kayit");
        repo.upsert_location_profile(andirin)
            .await
            .expect("andirin kayit");

        let active = repo
            .get_active_location_profile()
            .await
            .expect("aktif okuma")
            .expect("aktif profil var");
        assert_eq!(active.id, "prof-andirin");

        let switched = repo
            .set_active_location_profile("prof-of")
            .await
            .expect("gecis");
        assert_eq!(switched.id, "prof-of");
        assert!(switched.is_active);
    }

    #[tokio::test]
    async fn fts5_matches_turkish_folded_queries_including_dotless_i() {
        let repo = SqliteRepository::open_in_memory().expect("db acilmali");
        let prof = sample_profile("prof-of", "Trabzon / Of", "Trabzon", "Of", true);
        repo.upsert_location_profile(prof).await.expect("profil");
        repo.upsert_stores(&[sample_store("bim-1", MarketChain::Bim, "prof-of", &now_rfc3339())])
            .await
            .expect("sube");
        repo.upsert_products(&[
            sample_product("p-kasar", "Teksüt Kaşar Peyniri 700 Gr"),
            sample_product("p-ispanak", "Dondurulmuş Ispanak 450 Gr"),
            sample_product("p-sut", "Sütaş Tam Yağlı Süt 1 L"),
        ])
        .await
        .expect("urunler");

        repo.record_price_observations(&[PriceObservation {
            product_key: "p-kasar".to_string(),
            store_id: "bim-1".to_string(),
            chain: MarketChain::Bim,
            price_try: 419.0,
            unit_price_try: Some(598.57),
            unit_price_basis: Some(UnitPriceBasis::Kg),
            is_discounted: false,
            observed_at: now_rfc3339(),
            source_adapter: "marketfiyati".to_string(),
        }])
        .await
        .expect("fiyat");

        let kasar_hits = repo
            .search_local_products_fts("kasar", "prof-of", 10)
            .await
            .expect("fts kasar");
        assert_eq!(kasar_hits.len(), 1);
        assert_eq!(kasar_hits[0].product.product_key, "p-kasar");
        assert_eq!(kasar_hits[0].offers.len(), 1);

        let ispanak_hits = repo
            .search_local_products_fts("ispanak", "prof-of", 10)
            .await
            .expect("fts ispanak");
        assert_eq!(ispanak_hits.len(), 1);
        assert_eq!(ispanak_hits[0].product.product_key, "p-ispanak");

        let ispanak_tr = repo
            .search_local_products_fts("Ispanak", "prof-of", 10)
            .await
            .expect("fts Ispanak");
        assert_eq!(ispanak_tr.len(), 1);

        let sut_hits = repo
            .search_local_products_fts("sut", "prof-of", 10)
            .await
            .expect("fts sut");
        assert_eq!(sut_hits.len(), 1);
        assert_eq!(sut_hits[0].product.product_key, "p-sut");
    }

    #[tokio::test]
    async fn delta_price_history_touches_same_price_and_appends_on_change() {
        let repo = SqliteRepository::open_in_memory().expect("db acilmali");
        let prof = sample_profile("prof-of", "Trabzon / Of", "Trabzon", "Of", true);
        repo.upsert_location_profile(prof).await.expect("profil");
        repo.upsert_stores(&[sample_store("bim-1", MarketChain::Bim, "prof-of", &now_rfc3339())])
            .await
            .expect("sube");
        repo.upsert_products(&[sample_product("p-1", "Teksüt Kaşar Peyniri 700 Gr")])
            .await
            .expect("urun");

        let t1 = (Utc::now() - Duration::hours(5)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let t2 = (Utc::now() - Duration::hours(2)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let t3 = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);

        let s1 = repo
            .record_price_observations(&[PriceObservation {
                product_key: "p-1".to_string(),
                store_id: "bim-1".to_string(),
                chain: MarketChain::Bim,
                price_try: 419.0,
                unit_price_try: Some(598.57),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: t1.clone(),
                source_adapter: "marketfiyati".to_string(),
            }])
            .await
            .expect("ilk kayit");
        assert_eq!(s1.inserted, 1);
        assert_eq!(s1.touched, 0);

        let s2 = repo
            .record_price_observations(&[PriceObservation {
                product_key: "p-1".to_string(),
                store_id: "bim-1".to_string(),
                chain: MarketChain::Bim,
                price_try: 419.0,
                unit_price_try: Some(598.57),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: t2.clone(),
                source_adapter: "marketfiyati".to_string(),
            }])
            .await
            .expect("ayni fiyat");
        assert_eq!(s2.inserted, 0);
        assert_eq!(s2.touched, 1);

        let s3 = repo
            .record_price_observations(&[PriceObservation {
                product_key: "p-1".to_string(),
                store_id: "bim-1".to_string(),
                chain: MarketChain::Bim,
                price_try: 399.0,
                unit_price_try: Some(570.0),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: true,
                observed_at: t3,
                source_adapter: "marketfiyati".to_string(),
            }])
            .await
            .expect("degisen fiyat");
        assert_eq!(s3.inserted, 1);

        // Product upsert gecmisi silmemeli (INSERT OR REPLACE degil ON CONFLICT UPDATE)
        repo.upsert_products(&[sample_product("p-1", "Teksüt Kaşar Peyniri 700 Gr")])
            .await
            .expect("urun guncelle");

        let history = repo.get_price_history("p-1", 30).await.expect("gecmis");
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].price_try, 419.0);
        assert_eq!(history[0].observed_at, t1);
        assert_eq!(history[0].last_seen_at, t2);
        assert_eq!(history[1].price_try, 399.0);
        assert!(history[1].is_discounted);
    }

    #[tokio::test]
    async fn caches_stores_within_24h_ttl_and_tracks_top_queries() {
        let repo = SqliteRepository::open_in_memory().expect("db acilmali");
        let prof = sample_profile("prof-of", "Trabzon / Of", "Trabzon", "Of", true);
        repo.upsert_location_profile(prof).await.expect("profil");

        let fresh = (Utc::now() - Duration::hours(2)).to_rfc3339_opts(SecondsFormat::Secs, true);
        let stale = (Utc::now() - Duration::hours(26)).to_rfc3339_opts(SecondsFormat::Secs, true);

        repo.upsert_stores(&[
            sample_store("a101-fresh", MarketChain::A101, "prof-of", &fresh),
            sample_store("sok-stale", MarketChain::Sok, "prof-of", &stale),
        ])
        .await
        .expect("subeler");

        let cached = repo
            .get_cached_stores_for_profile("prof-of", 24)
            .await
            .expect("cached");
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].id, "a101-fresh");

        repo.upsert_products(&[
            sample_product("p-kasar", "Teksüt Kaşar Peyniri 700 Gr"),
            sample_product("p-sut", "Sütaş Tam Yağlı Süt 1 L"),
        ])
        .await
        .expect("urunler");

        // Ham yarim aramalar kesinlikle top_queries icine yazilmamali
        repo.record_query_interaction("kas", "kaş", None, InteractionKind::Search)
            .await
            .expect("ignored search");
        repo.record_query_interaction("kasa", "kaşa", Some("p-kasar"), InteractionKind::Search)
            .await
            .expect("ignored search with key");

        // Yalnizca gercek urun etkilesimleri (View + product_key) kaydedilmeli
        repo.record_query_interaction(
            "teksut kasar peyniri 700 gr",
            "Teksüt Kaşar Peyniri 700 Gr",
            Some("p-kasar"),
            InteractionKind::View,
        )
        .await
        .expect("v1");
        repo.record_query_interaction(
            "teksut kasar peyniri 700 gr",
            "Teksüt Kaşar Peyniri 700 Gr",
            Some("p-kasar"),
            InteractionKind::View,
        )
        .await
        .expect("v2");
        repo.record_query_interaction(
            "sutas tam yagli sut 1 l",
            "Sütaş Tam Yağlı Süt 1 L",
            Some("p-sut"),
            InteractionKind::View,
        )
        .await
        .expect("v3");

        let top = repo.get_top_queries(20).await.expect("top");
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].normalized_query, "teksut kasar peyniri 700 gr");
        assert_eq!(top[0].view_count, 2);
        assert_eq!(top[0].canonical_product_key.as_deref(), Some("p-kasar"));
    }

    #[tokio::test]
    async fn migration_0003_cleans_corrupted_bim_deals_and_partial_queries() {
        let conn = Connection::open_in_memory().expect("db");
        conn.execute_batch("PRAGMA foreign_keys = ON;").expect("fk");
        SqliteRepository::apply_migration(&conn, 1, SCHEMA_0001_SQL).expect("m1");
        SqliteRepository::apply_migration(&conn, 2, SCHEMA_0002_SQL).expect("m2");

        let now = now_rfc3339();
        conn.execute(
            "INSERT INTO products (
                product_key, title, canonical_name, unit_type, pack_count, source_adapter, first_seen_at, updated_at
             ) VALUES ('p-real', 'Gerçek Ürün 500 g', 'gercek urun 500 g', 'GRAM', 1, 'marketfiyati', ?1, ?1)",
            params![now],
        )
        .expect("prod");
        conn.execute(
            "INSERT INTO top_queries (normalized_query, display_label, canonical_product_key, search_count, view_count, is_pinned, last_interacted_at)
             VALUES ('kas', 'kaş', NULL, 2, 0, 0, ?1),
                    ('kasa', 'kaşa', 'p-real', 1, 0, 0, ?1),
                    ('gercek urun 500 g', 'Gerçek Ürün 500 g', 'p-real', 0, 3, 0, ?1)",
            params![now],
        )
        .expect("tq");
        conn.execute(
            "INSERT INTO aktuel_deals (
                id, chain, source_adapter, external_ref, title, canonical_name, unit_type,
                pack_count, promo_price_try, valid_from, date_label, badge_label, fetched_at
             ) VALUES ('bad-1', 'BIM', 'bim_aktuel', 'ref-1', 'Bozuk', 'bozuk', 'UNKNOWN', 1, 28900.0, '2026-12-25', '25 Aralık', 'Cuma BİM 28900 ₺', ?1)",
            params![now],
        )
        .expect("deal");
        conn.execute(
            "INSERT INTO aktuel_sync_state (source_adapter, last_fetched_at, expires_at, item_count)
             VALUES ('bim_aktuel', ?1, ?1, 1)",
            params![now],
        )
        .expect("sync_state");

        SqliteRepository::apply_migration(&conn, 3, SCHEMA_0003_SQL).expect("m3");

        let deals_left: i64 = conn
            .query_row("SELECT COUNT(*) FROM aktuel_deals", [], |r| r.get(0))
            .expect("count deals");
        let sync_left: i64 = conn
            .query_row("SELECT COUNT(*) FROM aktuel_sync_state", [], |r| r.get(0))
            .expect("count sync");
        let tq_left: i64 = conn
            .query_row("SELECT COUNT(*) FROM top_queries", [], |r| r.get(0))
            .expect("count tq");
        assert_eq!(deals_left, 0);
        assert_eq!(sync_left, 0);
        assert_eq!(tq_left, 1);
    }

    #[tokio::test]
    async fn basket_crud_unique_increment_settings_and_aktuel_deals() {
        let repo = SqliteRepository::open_in_memory().expect("db acilmali");
        let prof = sample_profile("prof-of", "Trabzon / Of", "Trabzon", "Of", true);
        repo.upsert_location_profile(prof).await.expect("profil");
        repo.upsert_stores(&[sample_store("bim-1", MarketChain::Bim, "prof-of", &now_rfc3339())])
            .await
            .expect("sube");
        repo.upsert_products(&[
            sample_product("p-1", "Teksüt Kaşar Peyniri 700 Gr"),
            sample_product("p-2", "Sütaş Kaşar Peyniri 500 Gr"),
        ])
        .await
        .expect("urunler");
        repo.record_price_observations(&[PriceObservation {
            product_key: "p-1".to_string(),
            store_id: "bim-1".to_string(),
            chain: MarketChain::Bim,
            price_try: 419.0,
            unit_price_try: Some(598.57),
            unit_price_basis: Some(UnitPriceBasis::Kg),
            is_discounted: false,
            observed_at: now_rfc3339(),
            source_adapter: "marketfiyati".to_string(),
        }])
        .await
        .expect("fiyat");

        // Sepete ekle + ayni urunu tekrar ekle -> adet artar, tek satir kalir
        let added1 = repo.add_basket_item("p-1", 1, Some("Tostluk")).await.expect("add1");
        assert_eq!(added1.quantity, 1);
        assert_eq!(added1.note.as_deref(), Some("Tostluk"));

        let added2 = repo.add_basket_item("p-1", 2, None).await.expect("add2");
        assert_eq!(added2.id, added1.id);
        assert_eq!(added2.quantity, 3);
        assert_eq!(added2.note.as_deref(), Some("Tostluk"));

        let _ = repo.add_basket_item("p-2", 1, None).await.expect("add p-2");
        let list = repo.list_basket_items(Some("prof-of")).await.expect("list");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].offers.len(), 1);

        // Checked isaretle ve temizle
        let updated = repo
            .update_basket_item(&added1.id, Some(2), Some(None), Some(true))
            .await
            .expect("update");
        assert_eq!(updated.quantity, 2);
        assert!(updated.note.is_none());
        assert!(updated.is_checked);

        let cleared = repo.clear_checked_basket_items().await.expect("clear");
        assert_eq!(cleared, 1);
        assert_eq!(repo.list_basket_items(Some("prof-of")).await.expect("list2").len(), 1);

        // Default optimizer ayarlari ve guncelleme
        let default_settings = repo.get_optimizer_settings().await.expect("settings");
        assert_eq!(default_settings.max_stores, 2);
        assert_eq!(default_settings.min_savings_try, 50.0);

        let saved = repo
            .save_optimizer_settings(OptimizerSettings {
                max_stores: 3,
                min_savings_try: 35.0,
                updated_at: now_rfc3339(),
            })
            .await
            .expect("save settings");
        assert_eq!(saved.max_stores, 3);
        assert_eq!(saved.min_savings_try, 35.0);

        // Katalog aday havuzu (Turkce katlanmis kategori eslesmesi)
        let pool = repo
            .get_profile_catalog_offers("prof-of", &["peynır".to_string()], &[])
            .await
            .expect("pool");
        assert_eq!(pool.len(), 1);
        assert_eq!(pool[0].product.product_key, "p-1");

        // Aktuel firsat kaydi + tarih filtresi
        let active_deal = AktuelDeal {
            id: "deal-1".to_string(),
            chain: MarketChain::Bim,
            source_adapter: "bim_aktuel".to_string(),
            external_ref: "kasar-1".to_string(),
            title: "Teksüt Kaşar Peyniri 1 Kg".to_string(),
            brand: Some("Teksüt".to_string()),
            canonical_name: fold_turkish_ascii("Teksüt Kaşar Peyniri 1 Kg"),
            unit_type: UnitType::Gram,
            net_quantity: Some(1000.0),
            pack_count: 1,
            promo_price_try: 499.0,
            unit_price_try: Some(499.0),
            unit_price_basis: Some(UnitPriceBasis::Kg),
            valid_from: "2026-12-25".to_string(),
            valid_until: Some("2026-12-31".to_string()),
            date_label: "25 Aralık Cuma".to_string(),
            badge_label: "Cuma BİM 499 ₺".to_string(),
            image_url: None,
            fetched_at: now_rfc3339(),
        };
        let expired_deal = AktuelDeal {
            id: "deal-old".to_string(),
            external_ref: "kasar-old".to_string(),
            valid_from: "2026-12-01".to_string(),
            valid_until: Some("2026-12-07".to_string()),
            ..active_deal.clone()
        };
        repo.upsert_aktuel_deals("bim_aktuel", &[active_deal, expired_deal])
            .await
            .expect("upsert deals");

        let active = repo.list_active_aktuel_deals("2026-12-26").await.expect("active deals");
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].external_ref, "kasar-1");

        let sync_state = AktuelSyncState {
            source_adapter: "bim_aktuel".to_string(),
            last_fetched_at: now_rfc3339(),
            expires_at: (Utc::now() + Duration::hours(6)).to_rfc3339_opts(SecondsFormat::Secs, true),
            item_count: 1,
            last_error_code: None,
        };
        repo.put_aktuel_sync_state(&sync_state).await.expect("put sync");
        let loaded_sync = repo.get_aktuel_sync_state("bim_aktuel").await.expect("get sync");
        assert_eq!(loaded_sync.map(|s| s.item_count), Some(1));
    }

    #[tokio::test]
    async fn migration_0006_creates_indexes_and_batch_loader_preserves_order() {
        let repo = SqliteRepository::open_in_memory().expect("db acilmali");

        // 0006 indekslerinin olustugunu dogrula
        let (has_ph_idx, has_tq_idx) = repo
            .run_blocking(|conn| {
                let ph: Option<String> = conn
                    .query_row(
                        "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_price_history_product_last_seen'",
                        [],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_db_err)?;
                let tq: Option<String> = conn
                    .query_row(
                        "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_top_queries_views'",
                        [],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_db_err)?;
                Ok((ph.is_some(), tq.is_some()))
            })
            .await
            .expect("index check");
        assert!(has_ph_idx);
        assert!(has_tq_idx);

        // Coklu urun + coklu sube + gecmis fiyat ile toplu load_products_with_offers siralamasi
        let prof = sample_profile("prof-1", "Ev", "İstanbul", "Kadıköy", true);
        repo.upsert_location_profile(prof).await.expect("profil");
        let now = now_rfc3339();
        let older = (Utc::now() - Duration::hours(4)).to_rfc3339_opts(SecondsFormat::Secs, true);
        repo.upsert_stores(&[
            sample_store("bim-1", MarketChain::Bim, "prof-1", &now),
            sample_store("a101-1", MarketChain::A101, "prof-1", &now),
        ])
        .await
        .expect("subeler");
        repo.upsert_products(&[
            sample_product("p-a", "Ürün A 500 Gr"),
            sample_product("p-b", "Ürün B 500 Gr"),
            sample_product("p-c", "Ürün C 500 Gr"),
        ])
        .await
        .expect("urunler");

        repo.record_price_observations(&[
            // p-a: bim eski 250 -> yeni 190 (en ucuz), a101 210
            PriceObservation {
                product_key: "p-a".to_string(),
                store_id: "bim-1".to_string(),
                chain: MarketChain::Bim,
                price_try: 250.0,
                unit_price_try: Some(500.0),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: older.clone(),
                source_adapter: "marketfiyati".to_string(),
            },
            PriceObservation {
                product_key: "p-a".to_string(),
                store_id: "bim-1".to_string(),
                chain: MarketChain::Bim,
                price_try: 190.0,
                unit_price_try: Some(380.0),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: true,
                observed_at: now.clone(),
                source_adapter: "marketfiyati".to_string(),
            },
            PriceObservation {
                product_key: "p-a".to_string(),
                store_id: "a101-1".to_string(),
                chain: MarketChain::A101,
                price_try: 210.0,
                unit_price_try: Some(420.0),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: now.clone(),
                source_adapter: "marketfiyati".to_string(),
            },
            // p-c: sadece a101 120
            PriceObservation {
                product_key: "p-c".to_string(),
                store_id: "a101-1".to_string(),
                chain: MarketChain::A101,
                price_try: 120.0,
                unit_price_try: Some(240.0),
                unit_price_basis: Some(UnitPriceBasis::Kg),
                is_discounted: false,
                observed_at: now,
                source_adapter: "marketfiyati".to_string(),
            },
        ])
        .await
        .expect("fiyatlar");

        // Ozel ordered_keys sirasi: [p-c, p-b, p-a] -> ayni sirada donmeli
        let ordered = vec!["p-c".to_string(), "p-b".to_string(), "p-a".to_string()];
        let loaded = repo
            .get_latest_offers_for_products(&ordered, "prof-1")
            .await
            .expect("batch load");
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[0].product.product_key, "p-c");
        assert_eq!(loaded[1].product.product_key, "p-b");
        assert_eq!(loaded[2].product.product_key, "p-a");

        // p-b teklifsiz, p-c tek teklif, p-a en guncel 2 teklif birim fiyata gore artan sirali
        assert!(loaded[1].offers.is_empty());
        assert_eq!(loaded[0].offers.len(), 1);
        assert_eq!(loaded[2].offers.len(), 2);
        assert_eq!(loaded[2].offers[0].store_id, "bim-1");
        assert_eq!(loaded[2].offers[0].price_try, 190.0);
        assert_eq!(loaded[2].offers[1].store_id, "a101-1");
        assert_eq!(loaded[2].offers[1].price_try, 210.0);
    }

    #[tokio::test]
    async fn migration_0007_basket_templates_crud_apply_and_cascade() {
        let repo = SqliteRepository::open_in_memory().expect("in-memory db");
        let now = now_rfc3339();

        // Bos isim veya bos sepet hata vermeli
        assert!(repo.save_basket_as_template("   ", None).await.is_err());
        assert!(repo.save_basket_as_template("Haftalik Temel", None).await.is_err());

        repo.upsert_products(&[
            Product {
                product_key: "p-sut".to_string(),
                barcode: None,
                title: "Sutas Sut 1 L".to_string(),
                brand: Some("Sutas".to_string()),
                canonical_name: "sutas sut 1 l".to_string(),
                canonical_category: Some("Sut".to_string()),
                unit_type: UnitType::Milliliter,
                net_quantity: Some(1000.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: now.clone(),
                updated_at: now.clone(),
            },
            Product {
                product_key: "p-peynir".to_string(),
                barcode: None,
                title: "Teksut Kasar 700 g".to_string(),
                brand: Some("Teksut".to_string()),
                canonical_name: "teksut kasar 700 g".to_string(),
                canonical_category: Some("Peynir".to_string()),
                unit_type: UnitType::Gram,
                net_quantity: Some(700.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: now.clone(),
                updated_at: now.clone(),
            },
        ])
        .await
        .expect("products");

        let b1 = repo
            .add_basket_item("p-sut", 2, Some("Gunluk"))
            .await
            .expect("b1");
        let b2 = repo
            .add_basket_item("p-peynir", 1, None)
            .await
            .expect("b2");

        let tpl = repo
            .save_basket_as_template("Haftalik Temel", None)
            .await
            .expect("save template");
        assert_eq!(tpl.name, "Haftalik Temel");
        assert_eq!(tpl.items.len(), 2);
        assert_eq!(tpl.items[0].product_key, "p-sut");
        assert_eq!(tpl.items[0].quantity, 2);
        assert_eq!(tpl.items[0].note.as_deref(), Some("Gunluk"));

        let listed = repo.list_basket_templates().await.expect("list templates");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].items.len(), 2);

        // Sepeti temizle ve sadece tek urunu uygula
        repo.remove_basket_item(&b1.id).await.expect("rm b1");
        repo.remove_basket_item(&b2.id).await.expect("rm b2");
        assert!(repo.list_basket_items(None).await.expect("empty").is_empty());

        let single_keys = vec!["p-peynir".to_string()];
        let applied_one = repo
            .apply_basket_template(&tpl.id, Some(&single_keys))
            .await
            .expect("apply single");
        assert_eq!(applied_one, 1);
        let after_single = repo.list_basket_items(None).await.expect("after single");
        assert_eq!(after_single.len(), 1);
        assert_eq!(after_single[0].product.product_key, "p-peynir");

        // Tum sablonu uygula -> p-sut eklenir (2 adet), p-peynir adedi 1+1=2 olur
        let applied_all = repo
            .apply_basket_template(&tpl.id, None)
            .await
            .expect("apply all");
        assert_eq!(applied_all, 2);
        let after_all = repo.list_basket_items(None).await.expect("after all");
        assert_eq!(after_all.len(), 2);
        let peynir_row = after_all
            .iter()
            .find(|x| x.product.product_key == "p-peynir")
            .expect("peynir");
        assert_eq!(peynir_row.item.quantity, 2);

        // Sablondan tek urun cikar
        repo.remove_template_item(&tpl.id, "p-peynir")
            .await
            .expect("remove tpl item");
        let after_rm_item = repo.list_basket_templates().await.expect("list after rm");
        assert_eq!(after_rm_item[0].items.len(), 1);
        assert_eq!(after_rm_item[0].items[0].product_key, "p-sut");

        // Sablonu sil ve ON DELETE CASCADE ile alt kalemlerin de silindigini dogrula
        repo.delete_basket_template(&tpl.id)
            .await
            .expect("delete tpl");
        assert!(repo.list_basket_templates().await.expect("empty tpls").is_empty());

        let remaining_children: i64 = repo
            .run_blocking(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM basket_template_items",
                    [],
                    |row| row.get(0),
                )
                .map_err(map_db_err)
            })
            .await
            .expect("count children");
        assert_eq!(remaining_children, 0);
    }

    #[tokio::test]
    async fn local_backup_export_and_import_into_clean_db_restores_all_data() {
        use crate::services::backup::BackupService;

        let src_repo = Arc::new(SqliteRepository::open_in_memory().expect("src db"));
        let now = now_rfc3339();

        src_repo
            .upsert_location_profile(LocationProfile {
                id: "loc-of".to_string(),
                label: "Trabzon / Of".to_string(),
                city: "Trabzon".to_string(),
                district: "Of".to_string(),
                latitude: 40.9476,
                longitude: 40.2694,
                radius_km: 5.0,
                is_active: true,
                created_at: now.clone(),
                updated_at: now.clone(),
            })
            .await
            .expect("profile");

        src_repo
            .upsert_products(&[
                Product {
                    product_key: "p-ref-1".to_string(),
                    barcode: None,
                    title: "Sutas Sut 1 L".to_string(),
                    brand: Some("Sutas".to_string()),
                    canonical_name: "sutas sut 1 l".to_string(),
                    canonical_category: Some("Sut".to_string()),
                    unit_type: UnitType::Milliliter,
                    net_quantity: Some(1000.0),
                    pack_count: 1,
                    image_url: None,
                    source_adapter: "marketfiyati".to_string(),
                    first_seen_at: now.clone(),
                    updated_at: now.clone(),
                },
                Product {
                    product_key: "p-unref".to_string(),
                    barcode: None,
                    title: "Sadece Katalog Urunu".to_string(),
                    brand: None,
                    canonical_name: "sadece katalog urunu".to_string(),
                    canonical_category: None,
                    unit_type: UnitType::Piece,
                    net_quantity: Some(1.0),
                    pack_count: 1,
                    image_url: None,
                    source_adapter: "marketfiyati".to_string(),
                    first_seen_at: now.clone(),
                    updated_at: now.clone(),
                },
            ])
            .await
            .expect("products");

        src_repo
            .add_basket_item("p-ref-1", 3, Some("Gunluk"))
            .await
            .expect("basket");
        src_repo
            .save_basket_as_template("Haftalik Temel", None)
            .await
            .expect("template");
        src_repo
            .save_optimizer_settings(OptimizerSettings {
                max_stores: 3,
                min_savings_try: 75.0,
                updated_at: now.clone(),
            })
            .await
            .expect("settings");
        src_repo
            .record_query_interaction("sutas sut", "Sutas Sut 1 L", Some("p-ref-1"), InteractionKind::View)
            .await
            .expect("top query");

        let tmp_dir = std::env::temp_dir().join(format!("vmarket-sqlite-test-{}", ulid::Ulid::new()));
        let src_backup = BackupService::new(src_repo.clone(), &tmp_dir);
        let json = src_backup.export_json().await.expect("export json");

        // Referans edilmeyen p-unref katalog urunu yedekte olmamali
        assert!(json.contains("p-ref-1"));
        assert!(!json.contains("p-unref"));

        let dst_repo = Arc::new(SqliteRepository::open_in_memory().expect("dst db"));
        let dst_backup = BackupService::new(dst_repo.clone(), &tmp_dir);
        let summary = dst_backup.import_json(&json).await.expect("import json");
        let _ = std::fs::remove_dir_all(&tmp_dir);

        assert_eq!(summary.profiles, 1);
        assert_eq!(summary.basket_items, 1);
        assert_eq!(summary.templates, 1);
        assert!(summary.top_queries >= 1);

        let active = dst_repo
            .get_active_location_profile()
            .await
            .expect("active")
            .expect("some active");
        assert_eq!(active.id, "loc-of");
        assert!(active.is_active);

        let basket = dst_repo.list_basket_items(None).await.expect("basket");
        assert_eq!(basket.len(), 1);
        assert_eq!(basket[0].item.quantity, 3);
        assert_eq!(basket[0].item.note.as_deref(), Some("Gunluk"));

        let templates = dst_repo.list_basket_templates().await.expect("templates");
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0].name, "Haftalik Temel");
        assert_eq!(templates[0].items.len(), 1);

        let settings = dst_repo.get_optimizer_settings().await.expect("settings");
        assert_eq!(settings.max_stores, 3);
        assert_eq!(settings.min_savings_try, 75.0);

        let queries = dst_repo.get_top_queries(20).await.expect("queries");
        assert!(queries.iter().any(|q| q.normalized_query == "sutas sut"));
    }

    #[tokio::test]
    async fn local_backup_merge_import_preserves_existing_active_profile_and_data() {
        use crate::services::backup::BackupService;

        let src_repo = Arc::new(SqliteRepository::open_in_memory().expect("src"));
        let dst_repo = Arc::new(SqliteRepository::open_in_memory().expect("dst"));
        let now = now_rfc3339();

        // Kaynak: Andirin (aktif) + p-src urunu
        src_repo
            .upsert_location_profile(LocationProfile {
                id: "loc-andirin".to_string(),
                label: "Kahramanmaras / Andirin".to_string(),
                city: "Kahramanmaras".to_string(),
                district: "Andirin".to_string(),
                latitude: 37.575,
                longitude: 36.3552,
                radius_km: 5.0,
                is_active: true,
                created_at: now.clone(),
                updated_at: now.clone(),
            })
            .await
            .expect("src profile");
        src_repo
            .upsert_products(&[Product {
                product_key: "p-src".to_string(),
                barcode: None,
                title: "Yedek Peynir 500 g".to_string(),
                brand: None,
                canonical_name: "yedek peynir 500 g".to_string(),
                canonical_category: Some("Peynir".to_string()),
                unit_type: UnitType::Gram,
                net_quantity: Some(500.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: now.clone(),
                updated_at: now.clone(),
            }])
            .await
            .expect("src prod");
        src_repo
            .add_basket_item("p-src", 1, None)
            .await
            .expect("src basket");

        // Hedef: Of (aktif) + p-dst urunu zaten var
        dst_repo
            .upsert_location_profile(LocationProfile {
                id: "loc-of".to_string(),
                label: "Trabzon / Of".to_string(),
                city: "Trabzon".to_string(),
                district: "Of".to_string(),
                latitude: 40.9476,
                longitude: 40.2694,
                radius_km: 5.0,
                is_active: true,
                created_at: now.clone(),
                updated_at: now.clone(),
            })
            .await
            .expect("dst profile");
        dst_repo
            .upsert_products(&[Product {
                product_key: "p-dst".to_string(),
                barcode: None,
                title: "Mevcut Cay 1 kg".to_string(),
                brand: None,
                canonical_name: "mevcut cay 1 kg".to_string(),
                canonical_category: Some("Cay".to_string()),
                unit_type: UnitType::Gram,
                net_quantity: Some(1000.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: now.clone(),
                updated_at: now,
            }])
            .await
            .expect("dst prod");
        dst_repo
            .add_basket_item("p-dst", 2, None)
            .await
            .expect("dst basket");

        let tmp_dir = std::env::temp_dir().join(format!("vmarket-sqlite-test-{}", ulid::Ulid::new()));
        let json = BackupService::new(src_repo, &tmp_dir)
            .export_json()
            .await
            .expect("export");
        BackupService::new(dst_repo.clone(), &tmp_dir)
            .import_json(&json)
            .await
            .expect("merge import");
        let _ = std::fs::remove_dir_all(&tmp_dir);

        // Hedefin aktif profili loc-of olarak kalmali, loc-andirin is_active=false olarak eklenmeli
        let profiles = dst_repo.list_location_profiles().await.expect("profiles");
        assert_eq!(profiles.len(), 2);
        let active = dst_repo
            .get_active_location_profile()
            .await
            .expect("active")
            .expect("some");
        assert_eq!(active.id, "loc-of");

        // Her iki sepet kalemi de birlesmis olmali
        let basket = dst_repo.list_basket_items(None).await.expect("basket");
        assert_eq!(basket.len(), 2);
    }

    #[tokio::test]
    async fn local_backup_rejects_corrupt_json_and_unsupported_schema_version() {
        use crate::services::backup::BackupService;

        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        let now = now_rfc3339();
        repo.upsert_location_profile(LocationProfile {
            id: "loc-stay".to_string(),
            label: "Trabzon / Of".to_string(),
            city: "Trabzon".to_string(),
            district: "Of".to_string(),
            latitude: 40.9476,
            longitude: 40.2694,
            radius_km: 5.0,
            is_active: true,
            created_at: now.clone(),
            updated_at: now,
        })
        .await
        .expect("profile");

        let tmp_dir = std::env::temp_dir().join(format!("vmarket-sqlite-test-{}", ulid::Ulid::new()));
        let service = BackupService::new(repo.clone(), &tmp_dir);

        // Bozuk JSON
        let bad_json = service.import_json("{ bozuk json").await;
        assert!(bad_json.is_err());

        // Desteklenmeyen schema_version = 99
        let future_ver = service
            .import_json(
                r#"{"schemaVersion":99,"app":"Vmarket","exportedAt":"2026-12-27T00:00:00Z"}"#,
            )
            .await;
        assert!(future_ver.is_err());

        // Mevcut veri bozulmamali
        let profiles = repo.list_location_profiles().await.expect("profiles");
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].id, "loc-stay");
    }

    #[tokio::test]
    async fn save_template_with_selected_keys_and_add_template_item_without_touching_basket() {
        let repo = SqliteRepository::open_in_memory().expect("db");
        let now = now_rfc3339();

        repo.upsert_products(&[
            Product {
                product_key: "p-1".to_string(),
                barcode: None,
                title: "Sutas Sut 1 L".to_string(),
                brand: Some("Sutas".to_string()),
                canonical_name: "sutas sut 1 l".to_string(),
                canonical_category: Some("Sut".to_string()),
                unit_type: UnitType::Milliliter,
                net_quantity: Some(1000.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: now.clone(),
                updated_at: now.clone(),
            },
            Product {
                product_key: "p-2".to_string(),
                barcode: None,
                title: "Teksut Kasar 700 g".to_string(),
                brand: Some("Teksut".to_string()),
                canonical_name: "teksut kasar 700 g".to_string(),
                canonical_category: Some("Peynir".to_string()),
                unit_type: UnitType::Gram,
                net_quantity: Some(700.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: now.clone(),
                updated_at: now.clone(),
            },
            Product {
                product_key: "p-3".to_string(),
                barcode: None,
                title: "Domestos 750 ml".to_string(),
                brand: Some("Domestos".to_string()),
                canonical_name: "domestos 750 ml".to_string(),
                canonical_category: Some("Temizlik".to_string()),
                unit_type: UnitType::Milliliter,
                net_quantity: Some(750.0),
                pack_count: 1,
                image_url: None,
                source_adapter: "marketfiyati".to_string(),
                first_seen_at: now.clone(),
                updated_at: now,
            },
        ])
        .await
        .expect("products");

        // Sepete p-1 ve p-2 ekle; sadece p-2 ile sablon kaydet
        repo.add_basket_item("p-1", 1, None).await.expect("b1");
        repo.add_basket_item("p-2", 2, Some("Taze"))
            .await
            .expect("b2");

        let only_p2 = vec!["p-2".to_string()];
        let selected_tpl = repo
            .save_basket_as_template("Kahvaltilik", Some(&only_p2))
            .await
            .expect("save selected");
        assert_eq!(selected_tpl.items.len(), 1);
        assert_eq!(selected_tpl.items[0].product_key, "p-2");
        assert_eq!(selected_tpl.items[0].quantity, 2);

        // Bos sablon olustur ve p-3'u sepete dokunmadan dogrudan sablona ekle
        let empty_keys: Vec<String> = Vec::new();
        let empty_tpl = repo
            .save_basket_as_template("Temizlik", Some(&empty_keys))
            .await
            .expect("empty template");
        assert!(empty_tpl.items.is_empty());

        let updated_tpl = repo
            .add_template_item(&empty_tpl.id, "p-3", 1, Some("Mutfak"))
            .await
            .expect("add_template_item");
        assert_eq!(updated_tpl.items.len(), 1);
        assert_eq!(updated_tpl.items[0].product_key, "p-3");
        assert_eq!(updated_tpl.items[0].note.as_deref(), Some("Mutfak"));

        // Sepet kirlenmemis olmali (hala sadece p-1 ve p-2)
        let basket = repo.list_basket_items(None).await.expect("basket");
        assert_eq!(basket.len(), 2);
        assert!(!basket.iter().any(|b| b.product.product_key == "p-3"));
    }

    #[tokio::test]
    async fn replace_backup_records_tombstones_only_for_deleted_basket_items() {
        use crate::domain::models::BackupImportMode;

        let repo = SqliteRepository::open_in_memory().expect("db");
        let now = now_rfc3339();

        repo.upsert_products(&[
            sample_product("p-keep", "Korunan Sut 1 L"),
            sample_product("p-drop", "Silinecek Peynir 500 g"),
        ])
        .await
        .expect("products");

        // Ilk durumda yalnizca p-keep sepette -> yedek al
        let kept_item = repo
            .add_basket_item("p-keep", 2, Some("Sabit"))
            .await
            .expect("add keep");
        let backup_payload = repo.export_local_backup().await.expect("export");

        // Yedekten sonra p-drop sepete eklenir
        let dropped_item = repo
            .add_basket_item("p-drop", 1, None)
            .await
            .expect("add drop");

        // ReplaceBasketAndTemplates ile yedegi geri yukle
        repo.import_local_backup(backup_payload, BackupImportMode::ReplaceBasketAndTemplates)
            .await
            .expect("replace import");

        // Sepette yalnizca p-keep kalmali
        let basket = repo.list_basket_items(None).await.expect("basket");
        assert_eq!(basket.len(), 1);
        assert_eq!(basket[0].item.id, kept_item.id);

        // sync_tombstones: p-drop yazilmis olmali, geri yuklenen p-keep silinmis olmali
        let tombstones: Vec<String> = repo
            .run_blocking(|conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT entity_id FROM sync_tombstones WHERE entity_type = 'basket_item'",
                    )
                    .map_err(map_db_err)?;
                let rows = stmt
                    .query_map([], |row| row.get::<_, String>(0))
                    .map_err(map_db_err)?;
                let mut ids = Vec::new();
                for row in rows {
                    ids.push(row.map_err(map_db_err)?);
                }
                Ok(ids)
            })
            .await
            .expect("tombstones");

        assert!(
            tombstones.contains(&dropped_item.id),
            "silinen eski basket_item tombstone'a yazilmali"
        );
        assert!(
            !tombstones.contains(&kept_item.id),
            "geri yuklenen basket_item tombstone'da kalmamali"
        );
        let _ = now;
    }

    #[tokio::test]
    async fn apply_basket_template_is_atomic_and_preserves_existing_quantities_and_clamps() {
        let repo = SqliteRepository::open_in_memory().expect("db");

        repo.upsert_products(&[
            sample_product("p-1", "Sutas Sut 1 L"),
            sample_product("p-2", "Teksut Kasar 700 g"),
            sample_product("p-3", "Caykur Cay 1000 g"),
        ])
        .await
        .expect("products");

        // Sablon olustur: p-1 (2 adet, notlu), p-2 (5 adet), p-3 (95 adet)
        let init_1 = repo
            .add_basket_item("p-1", 2, Some("Sablon notu"))
            .await
            .expect("init 1");
        let init_2 = repo.add_basket_item("p-2", 5, None).await.expect("init 2");
        let init_3 = repo
            .add_basket_item("p-3", 95, Some("Stok"))
            .await
            .expect("init 3");

        let tpl = repo
            .save_basket_as_template("Toplu Sablon", None)
            .await
            .expect("save tpl");

        // Sepeti temizle, ardindan p-1 (3 adet, checked) ve p-3 (10 adet) ekle
        repo.remove_basket_item(&init_1.id).await.expect("rm 1");
        repo.remove_basket_item(&init_2.id).await.expect("rm 2");
        repo.remove_basket_item(&init_3.id).await.expect("rm 3");

        let existing_1 = repo
            .add_basket_item("p-1", 3, Some("Eski not"))
            .await
            .expect("existing 1");
        repo.update_basket_item(&existing_1.id, None, None, Some(true))
            .await
            .expect("check 1");
        repo.add_basket_item("p-3", 10, None)
            .await
            .expect("existing 3");

        // Sablonu tek islemde uygula
        let applied = repo
            .apply_basket_template(&tpl.id, None)
            .await
            .expect("apply template");
        assert_eq!(applied, 3);

        let basket = repo.list_basket_items(None).await.expect("basket");
        assert_eq!(basket.len(), 3);

        let b1 = basket
            .iter()
            .find(|b| b.product.product_key == "p-1")
            .expect("b1");
        assert_eq!(b1.item.quantity, 5, "3 + 2 = 5 olmali");
        assert!(!b1.item.is_checked, "tekrar eklenen urun is_checked=false olmali");
        assert_eq!(b1.item.note.as_deref(), Some("Sablon notu"));

        let b2 = basket
            .iter()
            .find(|b| b.product.product_key == "p-2")
            .expect("b2");
        assert_eq!(b2.item.quantity, 5);

        let b3 = basket
            .iter()
            .find(|b| b.product.product_key == "p-3")
            .expect("b3");
        assert_eq!(b3.item.quantity, 99, "10 + 95 degeri 99'a sinirlanmali");
    }

    #[tokio::test]
    async fn backup_merge_does_not_overwrite_newer_local_records_with_older_backup() {
        use crate::services::backup::BackupService;

        let repo = Arc::new(SqliteRepository::open_in_memory().expect("db"));
        let t10 = "2026-12-27T10:00:00Z";
        let t12 = "2026-12-27T12:00:00Z";

        repo.upsert_location_profile(LocationProfile {
            id: "loc-of".to_string(),
            label: "Trabzon / Of (Eski)".to_string(),
            city: "Trabzon".to_string(),
            district: "Of".to_string(),
            latitude: 40.9476,
            longitude: 40.2694,
            radius_km: 5.0,
            is_active: true,
            created_at: t10.to_string(),
            updated_at: t10.to_string(),
        })
        .await
        .expect("profile t10");

        let mut prod = sample_product("p-lww", "Sutas Sut 1 L");
        prod.first_seen_at = t10.to_string();
        prod.updated_at = t10.to_string();
        repo.upsert_products(&[prod]).await.expect("product t10");

        let item = repo
            .add_basket_item("p-lww", 1, Some("Eski not"))
            .await
            .expect("basket t10");
        let item_id = item.id.clone();
        repo.run_blocking(move |conn| {
            conn.execute(
                "UPDATE basket_items SET created_at = ?2, updated_at = ?2 WHERE id = ?1",
                params![item_id, t10],
            )
            .map_err(map_db_err)?;
            Ok(())
        })
        .await
        .expect("stamp basket t10");

        repo.save_optimizer_settings(OptimizerSettings {
            max_stores: 2,
            min_savings_try: 50.0,
            updated_at: t10.to_string(),
        })
        .await
        .expect("settings t10");

        let tmp_dir = std::env::temp_dir().join(format!("vmarket-lww-test-{}", ulid::Ulid::new()));
        let backup_service = BackupService::new(repo.clone(), &tmp_dir);
        let backup_10_json = backup_service.export_json().await.expect("export t10");

        // Yerelde 12:00 zaman damgasiyla daha yeni degerlere guncelle
        repo.upsert_location_profile(LocationProfile {
            id: "loc-of".to_string(),
            label: "Trabzon / Of (Guncel)".to_string(),
            city: "Trabzon".to_string(),
            district: "Of".to_string(),
            latitude: 40.9476,
            longitude: 40.2694,
            radius_km: 8.0,
            is_active: true,
            created_at: t10.to_string(),
            updated_at: t12.to_string(),
        })
        .await
        .expect("profile t12");

        repo.update_basket_item(&item.id, Some(5), Some(Some("Guncel not".to_string())), None)
            .await
            .expect("basket t12");
        let item_id_t12 = item.id.clone();
        repo.run_blocking(move |conn| {
            conn.execute(
                "UPDATE basket_items SET updated_at = ?2 WHERE id = ?1",
                params![item_id_t12, t12],
            )
            .map_err(map_db_err)?;
            Ok(())
        })
        .await
        .expect("stamp basket t12");

        repo.save_optimizer_settings(OptimizerSettings {
            max_stores: 4,
            min_savings_try: 90.0,
            updated_at: t12.to_string(),
        })
        .await
        .expect("settings t12");

        // 10:00 yedeğini Merge modunda içeri aktar
        backup_service
            .import_json(&backup_10_json)
            .await
            .expect("merge import t10");
        let _ = std::fs::remove_dir_all(&tmp_dir);

        let basket = repo.list_basket_items(None).await.expect("basket after");
        assert_eq!(basket.len(), 1);
        assert_eq!(
            basket[0].item.quantity, 5,
            "eski yedek güncel quantity=5 değerini ezmemeli"
        );
        assert_eq!(basket[0].item.updated_at, t12);

        let settings = repo.get_optimizer_settings().await.expect("settings after");
        assert_eq!(
            settings.max_stores, 4,
            "eski yedek güncel max_stores=4 değerini ezmemeli"
        );
        assert_eq!(settings.updated_at, t12);

        let profiles = repo.list_location_profiles().await.expect("profiles after");
        assert_eq!(profiles.len(), 1);
        assert_eq!(
            profiles[0].label, "Trabzon / Of (Guncel)",
            "eski yedek güncel konum profilini ezmemeli"
        );
        assert_eq!(profiles[0].updated_at, t12);
    }

    #[tokio::test]
    async fn backup_restore_preserves_top_queries_not_in_basket_or_templates() {
        use crate::services::backup::BackupService;

        let src_repo = Arc::new(SqliteRepository::open_in_memory().expect("src db"));
        src_repo
            .upsert_products(&[sample_product("p-top-only", "Pinar Labne 300 Gr")])
            .await
            .expect("product");

        src_repo
            .record_query_interaction(
                "pinar labne 300 gr",
                "Pinar Labne 300 Gr",
                Some("p-top-only"),
                InteractionKind::View,
            )
            .await
            .expect("record view");

        let tmp_dir =
            std::env::temp_dir().join(format!("vmarket-topq-test-{}", ulid::Ulid::new()));
        let json = BackupService::new(src_repo, &tmp_dir)
            .export_json()
            .await
            .expect("export json");

        let dst_repo = Arc::new(SqliteRepository::open_in_memory().expect("dst db"));
        BackupService::new(dst_repo.clone(), &tmp_dir)
            .import_json(&json)
            .await
            .expect("import json");
        let _ = std::fs::remove_dir_all(&tmp_dir);

        let top = dst_repo.get_top_queries(20).await.expect("get top queries");
        let found = top
            .iter()
            .find(|q| q.normalized_query == "pinar labne 300 gr")
            .expect("sepette/sablonda olmayan top_query yedek sonrasi korunmali");
        assert_eq!(found.canonical_product_key.as_deref(), Some("p-top-only"));
    }

    #[tokio::test]
    async fn same_second_delete_and_readd_preserves_readded_basket_item_on_peer() {
        use crate::domain::models::SyncTombstone;

        let repo_b = SqliteRepository::open_in_memory().expect("db b");
        let t1 = "2026-12-27T10:00:00Z".to_string();
        let t2 = "2026-12-27T10:05:00Z".to_string();

        let mut prod = sample_product("p-sut", "Sütaş Tam Yağlı Süt 1 L");
        prod.first_seen_at = t1.clone();
        prod.updated_at = t1.clone();

        // Cihaz B'de T1 zaman damgali bi-old mevcut
        repo_b
            .apply_remote_sync_changes(&SyncChangeSet {
                products: vec![prod.clone()],
                basket_items: vec![BasketItem {
                    id: "bi-old".to_string(),
                    product_key: "p-sut".to_string(),
                    quantity: 1,
                    note: None,
                    is_checked: false,
                    sort_order: 0,
                    created_at: t1.clone(),
                    updated_at: t1,
                }],
                ..SyncChangeSet::default()
            })
            .await
            .expect("seed b with bi-old");

        // Cihaz A'dan ayni saniyeli (T2) hem bi-new hem tombstone(bi-old, T2) gelir
        repo_b
            .apply_remote_sync_changes(&SyncChangeSet {
                products: vec![prod],
                basket_items: vec![BasketItem {
                    id: "bi-new".to_string(),
                    product_key: "p-sut".to_string(),
                    quantity: 2,
                    note: Some("Yeniden eklendi".to_string()),
                    is_checked: false,
                    sort_order: 0,
                    created_at: t2.clone(),
                    updated_at: t2.clone(),
                }],
                tombstones: vec![SyncTombstone {
                    entity_type: "basket_item".to_string(),
                    entity_id: "bi-old".to_string(),
                    deleted_at: t2,
                }],
                ..SyncChangeSet::default()
            })
            .await
            .expect("apply same-second delete+readd");

        let basket = repo_b.list_basket_items(None).await.expect("list b");
        assert_eq!(
            basket.len(),
            1,
            "ayni saniyede silinip yeniden eklenen urun Cihaz B'de korunmali"
        );
        assert_eq!(basket[0].item.id, "bi-new");
        assert_eq!(basket[0].item.quantity, 2);
    }

    #[test]
    fn concurrent_sqlite_open_does_not_race_migrations() {
        let dir = tempdir().expect("tempdir");

        for iter in 0..5 {
            let db_path = dir.path().join(format!("concurrent-open-{iter}.db"));
            let barrier = Arc::new(std::sync::Barrier::new(6));
            let mut handles = Vec::with_capacity(6);

            for _ in 0..6 {
                let path = db_path.clone();
                let b = Arc::clone(&barrier);
                handles.push(std::thread::spawn(move || {
                    b.wait();
                    SqliteRepository::open(&path)
                }));
            }

            let mut results = Vec::with_capacity(6);
            for handle in handles {
                let res = handle.join().expect("thread join");
                results.push(res);
            }

            for (idx, res) in results.iter().enumerate() {
                assert!(
                    res.is_ok(),
                    "iterasyon {iter}, thread {idx} SqliteRepository::open basarisiz oldu: {:?}",
                    res.as_ref().err()
                );
            }

            let conn = Connection::open(&db_path).expect("verify conn");
            let mut stmt = conn
                .prepare("SELECT version FROM schema_migrations ORDER BY version ASC")
                .expect("prepare migrations");
            let versions: Vec<i64> = stmt
                .query_map([], |row| row.get::<_, i64>(0))
                .expect("query versions")
                .map(|r| r.expect("version row"))
                .collect();
            assert_eq!(
                versions,
                vec![1, 2, 3, 4, 5, 6, 7, 8, 9],
                "iterasyon {iter}: 1..=9 migration surumleri eksiksiz kayitli olmali"
            );
        }
    }

    #[test]
    fn opening_database_from_newer_schema_version_fails_safely() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("future-schema.db");

        {
            let _repo = SqliteRepository::open(&db_path).expect("initial open");
        }

        {
            let raw = Connection::open(&db_path).expect("raw open");
            raw.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (99, ?1)",
                params![now_rfc3339()],
            )
            .expect("insert future version 99");
        }

        let reopened = SqliteRepository::open(&db_path);
        let err = match reopened {
            Ok(_) => panic!("gelecek sema surumune (v99) sahip DB sessizce acilmamali"),
            Err(err) => err,
        };
        assert!(
            !err.retryable,
            "sema downgrade hatasi retryable=false olmali"
        );
    }

    #[test]
    fn failed_migration_rolls_back_without_recording_version() {
        let conn = Connection::open_in_memory().expect("in-memory db");
        conn.execute_batch("PRAGMA foreign_keys = ON;").expect("fk");
        SqliteRepository::apply_migration(&conn, 1, SCHEMA_0001_SQL).expect("m1");

        let outcome = SqliteRepository::apply_migration(
            &conn,
            99,
            "CREATE TABLE partial_should_rollback (id TEXT PRIMARY KEY); SELECT * FROM nonexistent_table_boom;",
        );
        assert!(
            outcome.is_err(),
            "hatali migration Err dondurmeli"
        );

        let recorded: Option<i64> = conn
            .query_row(
                "SELECT version FROM schema_migrations WHERE version = 99",
                [],
                |row| row.get(0),
            )
            .optional()
            .expect("query schema_migrations");
        assert!(
            recorded.is_none(),
            "basarisiz migration schema_migrations tablosuna yazilmamali"
        );

        let leaked_table: Option<String> = conn
            .query_row(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'partial_should_rollback'",
                [],
                |row| row.get(0),
            )
            .optional()
            .expect("query sqlite_master");
        assert!(
            leaked_table.is_none(),
            "basarisiz migration icindeki CREATE TABLE rollback ile geri alinmali"
        );
    }

    #[test]
    fn migration_0008_preserves_existing_tombstones_and_allows_basket_template_type() {
        let conn = Connection::open_in_memory().expect("in-memory db");
        conn.execute_batch("PRAGMA foreign_keys = ON;").expect("fk");

        SqliteRepository::apply_migration(&conn, 1, SCHEMA_0001_SQL).expect("m1");
        SqliteRepository::apply_migration(&conn, 2, SCHEMA_0002_SQL).expect("m2");
        SqliteRepository::apply_migration(&conn, 3, SCHEMA_0003_SQL).expect("m3");
        SqliteRepository::apply_migration(&conn, 4, SCHEMA_0004_SQL).expect("m4");
        SqliteRepository::apply_migration(&conn, 5, SCHEMA_0005_SQL).expect("m5");
        SqliteRepository::apply_migration(&conn, 6, SCHEMA_0006_SQL).expect("m6");
        SqliteRepository::apply_migration(&conn, 7, SCHEMA_0007_SQL).expect("m7");

        let now = now_rfc3339();
        conn.execute(
            "INSERT INTO sync_tombstones (entity_type, entity_id, deleted_at)
             VALUES ('basket_item', 'bi-existing-1', ?1)",
            params![now],
        )
        .expect("insert existing basket_item tombstone");

        // v7 semasinda 'basket_template' CHECK kisiti yuzunden hata vermeli
        let v7_insert = conn.execute(
            "INSERT INTO sync_tombstones (entity_type, entity_id, deleted_at)
             VALUES ('basket_template', 'tpl-check-1', ?1)",
            params![now],
        );
        assert!(
            v7_insert.is_err(),
            "v7 semasinda basket_template entity_type CHECK kisitina takilmali"
        );

        // 0008 migration uygula
        SqliteRepository::apply_migration(&conn, 8, SCHEMA_0008_SQL).expect("m8");

        // Onceki basket_item tombstone korunmus olmali
        let preserved: Option<String> = conn
            .query_row(
                "SELECT entity_id FROM sync_tombstones
                 WHERE entity_type = 'basket_item' AND entity_id = 'bi-existing-1'",
                [],
                |row| row.get(0),
            )
            .optional()
            .expect("query preserved tombstone");
        assert_eq!(
            preserved.as_deref(),
            Some("bi-existing-1"),
            "0008 migration mevcut sync_tombstones verilerini korumali"
        );

        // Artik 'basket_template' tombstone eklenebilmeli
        conn.execute(
            "INSERT INTO sync_tombstones (entity_type, entity_id, deleted_at)
             VALUES ('basket_template', 'tpl-allowed-1', ?1)",
            params![now],
        )
        .expect("0008 sonrasi basket_template tombstone eklenebilmeli");
    }

    #[tokio::test]
    async fn migration_0009_marks_existing_price_history_dirty_and_preserves_concurrent_touch() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("m0009-upgrade.db");
        let now = now_rfc3339();
        let old_ts = "2026-12-20T05:23:00Z".to_string();

        // v8 veritabani kur ve eski tarihli bir price_history satiri yaz
        {
            let conn = Connection::open(&db_path).expect("v8 conn");
            conn.execute_batch("PRAGMA foreign_keys = ON;").expect("fk");
            SqliteRepository::apply_migration(&conn, 1, SCHEMA_0001_SQL).expect("m1");
            SqliteRepository::apply_migration(&conn, 2, SCHEMA_0002_SQL).expect("m2");
            SqliteRepository::apply_migration(&conn, 3, SCHEMA_0003_SQL).expect("m3");
            SqliteRepository::apply_migration(&conn, 4, SCHEMA_0004_SQL).expect("m4");
            SqliteRepository::apply_migration(&conn, 5, SCHEMA_0005_SQL).expect("m5");
            SqliteRepository::apply_migration(&conn, 6, SCHEMA_0006_SQL).expect("m6");
            SqliteRepository::apply_migration(&conn, 7, SCHEMA_0007_SQL).expect("m7");
            SqliteRepository::apply_migration(&conn, 8, SCHEMA_0008_SQL).expect("m8");

            conn.execute(
                "INSERT INTO products (
                    product_key, barcode, title, brand, canonical_name, canonical_category,
                    unit_type, net_quantity, pack_count, image_url, source_adapter,
                    first_seen_at, updated_at
                 ) VALUES ('p-old', NULL, 'Eski Urun', 'Test', 'eski urun', 'Temel',
                           'PIECE', 1.0, 1, NULL, 'marketfiyati', ?1, ?1)",
                params![old_ts],
            )
            .expect("insert product");
            conn.execute(
                "INSERT INTO stores (
                    id, chain, branch_name, address, latitude, longitude,
                    location_profile_id, source_adapter, updated_at
                 ) VALUES ('st-old', 'BIM', 'Bim Merkez', NULL, NULL, NULL, NULL, 'marketfiyati', ?1)",
                params![old_ts],
            )
            .expect("insert store");
            conn.execute(
                "INSERT INTO price_history (
                    id, product_key, store_id, chain, price_try,
                    unit_price_try, unit_price_basis, is_discounted,
                    observed_at, last_seen_at, source_adapter
                 ) VALUES ('ph-old-1', 'p-old', 'st-old', 'BIM', 99.5,
                           99.5, 'PIECE', 0, ?1, ?1, 'marketfiyati')",
                params![old_ts],
            )
            .expect("insert v8 price_history");
        }

        // SqliteRepository::open 0009 migration'ini uygular ve mevcut satiri sync_dirty=1 yapar
        let repo = SqliteRepository::open(&db_path).expect("open upgraded repo");
        let pending_before = repo
            .collect_sync_changes_since(Some(&now))
            .await
            .expect("collect after 0009");
        assert_eq!(
            pending_before.price_history.len(),
            1,
            "0009 sonrasi eski tarihli mevcut satir sync_dirty=1 olarak push adayina girmeli"
        );
        let pushed_snapshot = pending_before.price_history.clone();

        // Push devam ederken yerelde ayni satir yeniden guncellenirse (touch):
        let touched_ts = "2026-12-21T09:00:00Z".to_string();
        repo.record_price_observations(&[PriceObservation {
            product_key: "p-old".to_string(),
            store_id: "st-old".to_string(),
            chain: MarketChain::Bim,
            price_try: 99.5,
            unit_price_try: Some(99.5),
            unit_price_basis: Some(UnitPriceBasis::Piece),
            is_discounted: true,
            observed_at: touched_ts,
            source_adapter: "marketfiyati".to_string(),
        }])
        .await
        .expect("concurrent touch");

        // Eski snapshot ile mark_price_history_synced cagrildiginda eszamanli degisiklik temizlenmemeli
        let cleared_stale = repo
            .mark_price_history_synced(&pushed_snapshot)
            .await
            .expect("mark stale snapshot");
        assert_eq!(
            cleared_stale, 0,
            "push sirasinda degisen satirin sync_dirty bayragi eski snapshot ile sifirlanmamali"
        );

        let still_pending = repo
            .collect_sync_changes_since(Some(&now))
            .await
            .expect("still pending");
        assert_eq!(still_pending.price_history.len(), 1);
        assert!(still_pending.price_history[0].is_discounted);

        // Guncel snapshot ile mark_price_history_synced -> artik temizlenmeli
        let cleared_fresh = repo
            .mark_price_history_synced(&still_pending.price_history)
            .await
            .expect("mark fresh snapshot");
        assert_eq!(cleared_fresh, 1);

        let after_clean = repo
            .collect_sync_changes_since(Some(&now))
            .await
            .expect("after clean");
        assert!(
            after_clean.price_history.is_empty(),
            "sync_dirty=0 olduktan sonra tekrarli sync'te yeniden toplanmamali"
        );
    }
