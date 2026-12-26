//! Everything that is kept: connectors, models, groups and tasks, and the rules between them.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Refusal,
    connector::Connector,
    fields::{Fields, flag, list, object, text, written},
    group::Group,
    id,
    model::{Model, Registration, Source, State},
    table::{MAX, Table},
    task::Task,
};

/// The indices that OpenSearch keeps these in, which its answers name.
pub const CONNECTORS: &str = ".plugins-ml-connector";
pub const MODELS: &str = ".plugins-ml-model";
pub const GROUPS: &str = ".plugins-ml-model-group";
pub const TASKS: &str = ".plugins-ml-task";

/// The most tasks that are kept; the oldest goes first.
const MAX_TASKS: usize = 200;

/// Makes a new id.
pub type NewId<'a> = &'a dyn Fn() -> Result<String, Refusal>;

/// What is kept.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Registry {
    pub connectors: Table<Connector>,
    pub models: Table<Model>,
    pub groups: Table<Group>,
    pub tasks: Table<Task>,
}

/// Where and when a change is made.
#[derive(Clone, Copy)]
pub struct At<'a> {
    pub now: i64,
    pub node: &'a str,
    pub new_id: NewId<'a>,
}

/// Checks where a connector sends requests to.
pub type Trust<'a> = &'a dyn Fn(&Connector) -> Result<(), Refusal>;

fn no_model() -> Refusal {
    Refusal::status(404, "Failed to find model")
}

fn no_group(id: &str) -> Refusal {
    Refusal::status(
        404,
        format!("Failed to find model group with the provided model group id: {id}"),
    )
}

fn check_room<T>(table: &Table<T>, what: &str) -> Result<(), Refusal> {
    if table.entries.len() < MAX {
        return Ok(());
    }
    Err(Refusal::bad(format!("There can be at most {MAX} {what}")))
}

/// The id that a request names for a new `what`, or a new one.
fn id_for<T>(
    what: &str,
    wanted: Option<String>,
    table: &Table<T>,
    new_id: NewId,
) -> Result<String, Refusal> {
    let Some(wanted) = wanted else {
        return new_id();
    };
    id::check(what, &wanted)?;
    if table.get(&wanted).is_some() {
        return Err(Refusal::status(
            409,
            format!("{what} id '{wanted}' already exists"),
        ));
    }
    Ok(wanted)
}

impl Registry {
    /// Keeps the connector that `body` describes.
    ///
    /// # Errors
    ///
    /// It cannot be used, or its id is taken.
    pub fn create_connector(
        &mut self,
        body: &Value,
        at: At,
        trust: Trust,
    ) -> Result<Value, Refusal> {
        let fields = object(body, "connector")?;
        if flag(fields, "dry_run")? == Some(true) {
            return Ok(json!({"connector_id": "dryRunConnector"}));
        }
        let mut connector = Connector::read(body)?;
        trust(&connector)?;
        check_room(&self.connectors, "connectors")?;
        let wanted = text(fields, "connector_id")?;
        let id = id_for("connector", wanted, &self.connectors, at.new_id)?;
        connector.created_time = Some(at.now);
        connector.last_updated_time = Some(at.now);
        self.connectors.put(&id, connector);
        Ok(json!({"connector_id": id}))
    }

    /// The connector `id`.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub fn connector(&self, id: &str) -> Result<&Connector, Refusal> {
        self.connectors.get(id).ok_or_else(|| {
            Refusal::status(
                404,
                format!("Failed to find connector with the provided connector id: {id}"),
            )
        })
    }

    /// Changes the connector `id`. Its models use it as it is now from their next call on.
    ///
    /// # Errors
    ///
    /// It is not there, or a change cannot be used.
    pub fn update_connector(
        &mut self,
        id: &str,
        body: &Value,
        at: At,
        trust: Trust,
    ) -> Result<Value, Refusal> {
        let mut connector = self.connector(id)?.clone();
        connector.update(body)?;
        trust(&connector)?;
        connector.last_updated_time = Some(at.now);
        Ok(self.connectors.update(CONNECTORS, id, connector))
    }

    /// Removes the connector `id`.
    ///
    /// # Errors
    ///
    /// A model uses it.
    pub fn delete_connector(&mut self, id: &str) -> Result<Value, Refusal> {
        let users: Vec<&str> = self
            .models
            .iter()
            .filter(|(_, model)| matches!(&model.source, Source::ConnectorId(used) if used == id))
            .map(|(id, _)| id.as_str())
            .collect();
        if !users.is_empty() {
            return Err(Refusal::status(
                409,
                format!(
                    "{} models are still using this connector, please delete or update the models first: [{}]",
                    users.len(),
                    users.join(", ")
                ),
            ));
        }
        Ok(self.connectors.remove(CONNECTORS, id))
    }

    /// Keeps the group that `body` describes.
    ///
    /// # Errors
    ///
    /// It has no name, or that of another group.
    pub fn create_group(&mut self, body: &Value, at: At) -> Result<Value, Refusal> {
        let group = Group::read(body, at.now)?;
        self.check_group_name(&group.name, None)?;
        check_room(&self.groups, "model groups")?;
        let id = (at.new_id)()?;
        self.groups.put(&id, group);
        Ok(json!({"model_group_id": id, "status": "CREATED"}))
    }

    fn check_group_name(&self, name: &str, own: Option<&str>) -> Result<(), Refusal> {
        let mut groups = self.groups.iter();
        let taken = groups.find(|(id, group)| group.name == name && Some(id.as_str()) != own);
        match taken {
            Some((id, _)) => Err(Refusal::bad(format!(
                "The name you provided is already being used by a model group with ID: {id}."
            ))),
            None => Ok(()),
        }
    }

    /// The group `id`.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub fn group(&self, id: &str) -> Result<&Group, Refusal> {
        self.groups.get(id).ok_or_else(|| no_group(id))
    }

    /// Changes the group `id`.
    ///
    /// # Errors
    ///
    /// It is not there, or its new name is taken.
    pub fn update_group(&mut self, id: &str, body: &Value, at: At) -> Result<Value, Refusal> {
        let mut group = self.group(id)?.clone();
        group.update(body, at.now)?;
        self.check_group_name(&group.name, Some(id))?;
        self.groups.put(id, group);
        Ok(json!({"status": "Updated"}))
    }

    /// Removes the group `id`.
    ///
    /// # Errors
    ///
    /// It has models.
    pub fn delete_group(&mut self, id: &str) -> Result<Value, Refusal> {
        if self
            .models
            .iter()
            .any(|(_, model)| model.model_group_id == id)
        {
            return Err(Refusal::status(
                409,
                "Cannot delete the model group when it has associated model versions",
            ));
        }
        Ok(self.groups.remove(GROUPS, id))
    }

    /// Keeps the model that `body` describes, and deploys it when `deploy` says so. Without a group it goes to the one
    /// that has its name.
    ///
    /// # Errors
    ///
    /// It cannot be used, its id is taken, or its connector or its group is not there.
    pub fn register(
        &mut self,
        body: &Value,
        deploy: bool,
        at: At,
        trust: Trust,
    ) -> Result<Value, Refusal> {
        let wanted = Registration::read(body)?;
        self.check_source(&wanted.source, trust)?;
        check_room(&self.models, "models")?;
        let id = id_for("model", wanted.id.clone(), &self.models, at.new_id)?;
        let group_id = match &wanted.group {
            Some(id) if self.groups.get(id).is_some() => id.clone(),
            Some(id) => {
                return Err(Refusal::new(
                    500,
                    "m_l_resource_not_found_exception",
                    format!("Model Group Response is empty for {id}"),
                ));
            }
            None => self.group_named(&wanted, at)?,
        };
        let version = self.next_version(&group_id, at.now)?;
        let mut model = Model::new(wanted, group_id, version, at.now);
        if deploy {
            model.deploy(at.node, at.now);
        }
        self.models.put(&id, model);
        let task = self.note("REGISTER_MODEL", &id, at)?;
        Ok(json!({"task_id": task, "status": "CREATED", "model_id": id}))
    }

    fn check_source(&self, source: &Source, trust: Trust) -> Result<(), Refusal> {
        match source {
            Source::ConnectorId(id) if self.connectors.get(id).is_none() => Err(Refusal::status(
                404,
                format!("Failed to find connector:{id}"),
            )),
            Source::ConnectorId(_) => Ok(()),
            Source::Connector(connector) => trust(connector),
        }
    }

    fn group_named(&mut self, wanted: &Registration, at: At) -> Result<String, Refusal> {
        let found = self
            .groups
            .iter()
            .find(|(_, group)| group.name == wanted.name);
        if let Some((id, _)) = found {
            return Ok(id.clone());
        }
        let id = (at.new_id)()?;
        let group = Group::new(wanted.name.clone(), wanted.description.clone(), at.now);
        self.groups.put(&id, group);
        Ok(id)
    }

    /// Counts a new model in the group `id`, and gives its number.
    fn next_version(&mut self, id: &str, now: i64) -> Result<u64, Refusal> {
        let mut group = self.group(id)?.clone();
        group.latest_version += 1;
        group.last_updated_time = now;
        let version = group.latest_version;
        self.groups.put(id, group);
        Ok(version)
    }

    /// Keeps a completed task, and gives its id.
    fn note(&mut self, kind: &str, model: &str, at: At) -> Result<String, Refusal> {
        let id = (at.new_id)()?;
        let task = Task {
            model_id: model.to_owned(),
            task_type: kind.to_owned(),
            function_name: "REMOTE".to_owned(),
            worker_node: vec![at.node.to_owned()],
            create_time: at.now,
            is_async: kind == "DEPLOY_MODEL",
        };
        self.tasks.put(&id, task);
        while self.tasks.entries.len() > MAX_TASKS {
            let oldest = self
                .tasks
                .entries
                .iter()
                .min_by_key(|(_, kept)| kept.seq_no);
            let Some(oldest) = oldest.map(|(id, _)| id.clone()) else {
                break;
            };
            self.tasks.entries.remove(&oldest);
        }
        Ok(id)
    }

    /// The model `id`.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub fn model(&self, id: &str) -> Result<&Model, Refusal> {
        self.models.get(id).ok_or_else(no_model)
    }

    /// The model `id`, for a request that shows it.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub fn found_model(&self, id: &str) -> Result<&Model, Refusal> {
        self.models.get(id).ok_or_else(|| {
            Refusal::status(
                404,
                format!("Failed to find model with the provided model id: {id}"),
            )
        })
    }

    /// The connector of the model `id`, and refuses a call that may not be. `auto` says whether a call deploys the
    /// models that say nothing about it.
    ///
    /// # Errors
    ///
    /// The model or its connector is not there, or it may not be called.
    pub fn called(&self, id: &str, auto: bool) -> Result<&Connector, Refusal> {
        let model = self.model(id)?;
        model.check_call(id, auto)?;
        match &model.source {
            Source::ConnectorId(id) => self.connector(id),
            Source::Connector(connector) => Ok(connector),
        }
    }

    /// Changes the model `id`.
    ///
    /// # Errors
    ///
    /// It, its new connector or its new group is not there, or a change cannot be used.
    pub fn update_model(
        &mut self,
        id: &str,
        body: &Value,
        at: At,
        trust: Trust,
    ) -> Result<Value, Refusal> {
        let mut model = self.model(id)?.clone();
        model.update(body, at.now)?;
        self.check_source(&model.source, trust)?;
        let group = text(object(body, "model")?, "model_group_id")?;
        if let Some(group) = group.filter(|group| *group != model.model_group_id) {
            if self.groups.get(&group).is_none() {
                return Err(Refusal::status(
                    404,
                    format!(
                        "Failed to find the model group with the provided model group id in the update model input, \
                         MODEL_GROUP_ID: {group}"
                    ),
                ));
            }
            model.model_version = self.next_version(&group, at.now)?;
            model.model_group_id = group;
        }
        Ok(self.models.update(MODELS, id, model))
    }

    /// Deploys the model `id`: from now on its calls are not refused for want of that.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub fn deploy(&mut self, id: &str, at: At) -> Result<Value, Refusal> {
        let mut model = self.model(id)?.clone();
        model.deploy(at.node, at.now);
        self.models.put(id, model);
        let task = self.note("DEPLOY_MODEL", id, at)?;
        Ok(json!({"task_id": task, "task_type": "DEPLOY_MODEL", "status": "COMPLETED"}))
    }

    /// Undeploys the model `id`.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub fn undeploy(&mut self, id: &str, at: At) -> Result<Value, Refusal> {
        self.model(id)?;
        Ok(self.undeploy_all(&[id.to_owned()], at))
    }

    /// Undeploys the models that `body` lists.
    ///
    /// # Errors
    ///
    /// It lists none.
    pub fn undeploy_listed(&mut self, body: &Value, at: At) -> Result<Value, Refusal> {
        let none = Fields::new();
        let fields = body.as_object().unwrap_or(&none);
        let ids: Vec<String> = list(fields, "model_ids")?
            .unwrap_or_default()
            .iter()
            .map(written)
            .collect();
        if ids.is_empty() {
            return Err(Refusal::bad("Must set specific model ids to undeploy"));
        }
        Ok(self.undeploy_all(&ids, at))
    }

    fn undeploy_all(&mut self, ids: &[String], at: At) -> Value {
        let mut stats = Fields::new();
        for id in ids {
            let mut model = self.models.get(id).cloned();
            let was = model.as_mut().is_some_and(|model| model.undeploy(at.now));
            if let Some(model) = model.filter(|_| was) {
                self.models.put(id, model);
            }
            let result = if was { "undeployed" } else { "not_found" };
            stats.insert(id.clone(), json!(result));
        }
        json!({at.node: {"stats": stats}})
    }

    /// Removes the model `id`.
    ///
    /// # Errors
    ///
    /// It is not there, or it is deployed.
    pub fn delete_model(&mut self, id: &str) -> Result<Value, Refusal> {
        if self.model(id)?.model_state == State::Deployed {
            return Err(Refusal::status(
                400,
                "Model cannot be deleted in deploying or deployed state. Try undeploy model first then delete",
            ));
        }
        Ok(self.models.remove(MODELS, id))
    }

    /// The task `id`.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub fn task(&self, id: &str) -> Result<&Task, Refusal> {
        let task = self.tasks.get(id);
        task.ok_or_else(|| Refusal::status(404, "Failed to find task"))
    }

    /// Removes the task `id`.
    pub fn delete_task(&mut self, id: &str) -> Value {
        self.tasks.remove(TASKS, id)
    }
}

#[cfg(test)]
mod tests;
