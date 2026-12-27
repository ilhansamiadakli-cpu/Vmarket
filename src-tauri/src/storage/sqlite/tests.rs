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
        assert!(repo.save_basket_as_template("   ").await.is_err());
        assert!(repo.save_basket_as_template("Haftalik Temel").await.is_err());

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
            .save_basket_as_template("Haftalik Temel")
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
