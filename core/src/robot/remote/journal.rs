use super::*;
fn delivery_key(envelope: &SignedAction) -> Result<Particle> {
    let (network, subject) = native_context(envelope)?;
    Ok(hash(
        &serde_json::to_vec(&(
            "cyb/native-delivery/1",
            network,
            subject,
            envelope.action.request,
        ))
        .map_err(err)?,
    ))
}
fn blob(graph: &ApplicationGraph, ns: Particle) -> Result<Option<(Head, Vec<u8>)>> {
    let Some(head) = graph.head(&ns).map_err(err)? else {
        return Ok(None);
    };
    let content = graph
        .get(&head.commit)
        .map_err(err)?
        .ok_or("missing outbox record")?;
    if content.codec() != Codec::Blob {
        return Err("invalid outbox codec".into());
    }
    Ok(Some((head, content.bytes().to_vec())))
}
fn store(
    graph: &ApplicationGraph,
    ns: Particle,
    expected: Option<Head>,
    request: Particle,
    bytes: Vec<u8>,
) -> Result<Head> {
    let content = Content::new(Codec::Blob, bytes).map_err(err)?;
    let head = Head {
        index: next_revision(expected.map(|h| h.index))?,
        commit: content.id(),
    };
    graph
        .commit(
            &Proposal {
                namespace: ns,
                expected,
                request,
                head,
                content: vec![content],
                required: expected.into_iter().map(|h| h.commit).collect(),
                claims: vec![],
            },
            |_| Ok(()),
        )
        .map_err(err)
}
fn accepted(graph: &ApplicationGraph, envelope: &SignedAction) -> Result<Option<Accepted>> {
    let ns = delivery_key(envelope)?;
    let Some((head, bytes)) = blob(graph, ns)? else {
        return Ok(None);
    };
    if head.index != 0 || graph.resolve(&ns, &envelope.action.request).map_err(err)? != Some(head) {
        return Err("invalid delivery receipt head".into());
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(err)?;
    if serde_json::to_vec(&value).map_err(err)? != bytes {
        return Err("noncanonical delivery record".into());
    }
    receipt(envelope, &value)?
        .ok_or("stored receipt is not accepted".into())
        .map(Some)
}
fn cursor_key(binding: Particle) -> Result<Particle> {
    Ok(hash(
        &serde_json::to_vec(&("cyb/native-cursor/1", binding)).map_err(err)?,
    ))
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    schema: String,
    binding: Particle,
    position: u64,
    previous: Option<Particle>,
}
fn cursor(graph: &ApplicationGraph, binding: Particle) -> Result<(Option<Head>, Option<u64>)> {
    let Some((head, bytes)) = blob(graph, cursor_key(binding)?)? else {
        return Ok((None, None));
    };
    let c: Cursor = serde_json::from_slice(&bytes).map_err(err)?;
    if c.schema != "cyb/native-cursor/1"
        || c.binding != binding
        || serde_json::to_vec(&c).map_err(err)? != bytes
        || (head.index == 0) != c.previous.is_none()
    {
        return Err("invalid native cursor".into());
    }
    if let Some(prior) = c.previous {
        graph
            .get(&prior)
            .map_err(err)?
            .ok_or("missing previous cursor")?;
    }
    Ok((Some(head), Some(c.position)))
}
impl Registry {
    pub fn native_receipt(&self, request: Particle) -> Result<Option<Accepted>> {
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        accepted(&graph, &envelope(&graph, request)?)
    }
    pub fn record_native_receipt(&self, request: Particle, value: &Value) -> Result<Head> {
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        let envelope = envelope(&graph, request)?;
        receipt(&envelope, value)?.ok_or("only accepted receipts are durable outcomes")?;
        let ns = delivery_key(&envelope)?;
        let bytes = serde_json::to_vec(value).map_err(err)?;
        if let Some((head, existing)) = blob(&graph, ns)? {
            accepted(&graph, &envelope)?;
            return if existing == bytes {
                Ok(head)
            } else {
                Err("conflicting endpoint receipt".into())
            };
        }
        store(&graph, ns, None, request, bytes)
    }
    /// A page preserves registry order, including non-action rows. Caller advances
    /// only through rows processed by advance_native_cursor's independent check.
    pub fn native_page(&self, binding: Particle) -> Result<Vec<(u64, Option<SignedAction>)>> {
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        if current(&graph)?.1.attachment(binding).is_none() {
            return Err("missing binding".into());
        }
        let (_, after) = cursor(&graph, binding)?;
        graph
            .history(&namespace(), after, 64)
            .map_err(err)?
            .into_iter()
            .map(|head| {
                let action = match read(&graph, head)?.command {
                    Command::Dispatch { action, evidence }
                        if action.attachment == binding
                            && matches!(action.kind.as_str(), "native/signal" | "native/pay") =>
                    {
                        let envelope = SignedAction::new(action, evidence).map_err(err)?;
                        native_context(&envelope)?;
                        Some(envelope)
                    }
                    _ => None,
                };
                Ok((head.index, action))
            })
            .collect()
    }
    pub fn advance_native_cursor(&self, binding: Particle, position: u64) -> Result<()> {
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        if current(&graph)?.1.attachment(binding).is_none() {
            return Err("missing binding".into());
        }
        let (head, after) = cursor(&graph, binding)?;
        if after.is_some_and(|p| p >= position) {
            return Ok(());
        }
        let rows = graph.history(&namespace(), after, 64).map_err(err)?;
        let mut found = false;
        for row in rows.into_iter().take_while(|r| r.index <= position) {
            if let Command::Dispatch { action, evidence } = read(&graph, row)?.command {
                if action.attachment == binding
                    && matches!(action.kind.as_str(), "native/signal" | "native/pay")
                {
                    let envelope = SignedAction::new(action, evidence).map_err(err)?;
                    if accepted(&graph, &envelope)?.is_none() {
                        return Err("cursor cannot skip an unresolved native action".into());
                    }
                }
            }
            found = row.index == position;
        }
        if !found {
            return Err("cursor must remain in the next bounded page".into());
        }
        let c = Cursor {
            schema: "cyb/native-cursor/1".into(),
            binding,
            position,
            previous: head.map(|h| h.commit),
        };
        let bytes = serde_json::to_vec(&c).map_err(err)?;
        store(&graph, cursor_key(binding)?, head, hash(&bytes), bytes)?;
        Ok(())
    }
    pub fn import_relay_marks(&self, path: &std::path::Path) -> Result<()> {
        self.import_legacy_marks(path, "cyb/legacy-relay-marks/1")
    }
    pub fn import_sync_marks(&self, path: &std::path::Path) -> Result<()> {
        self.import_legacy_marks(path, "cyb/legacy-sync-marks/1")
    }
    fn import_legacy_marks(&self, path: &std::path::Path, kind: &str) -> Result<()> {
        let Some(mut source) = cybergraph::legacy_file::LegacyFile::load(
            path,
            kind,
            1024 * 1024,
        )
        .map_err(err)?
        else {
            return if path.exists() {
                Err("unrecognized legacy relay directory".into())
            } else {
                Ok(())
            };
        };
        let graph = self.inner.lock().map_err(|_| "robot registry poisoned")?;
        let ns = hash(kind.as_bytes());
        let request = hash(source.bytes());
        if let Some((head, bytes)) = blob(&graph, ns)? {
            if bytes != source.bytes() || graph.resolve(&ns, &request).map_err(err)? != Some(head) {
                return Err("legacy relay marks differ from retained provenance".into());
            }
        } else {
            if source.is_retired() {
                return Err("retired relay marks require the original database".into());
            }
            store(&graph, ns, None, request, source.bytes().to_vec())?;
        }
        source.retire().map_err(err)
    }
}
