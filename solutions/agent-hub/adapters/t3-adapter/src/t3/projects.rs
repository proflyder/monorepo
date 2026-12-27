use serde::Deserialize;
use serde_json::json;

use super::client::Tool;
use super::{Credentials, Project, ProjectId, T3Client, T3Error};

const PAGE: usize = 50;
const MAX_PAGES: usize = 50;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectPage {
    projects: Vec<ProjectRow>,
    next_cursor: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectRow {
    id: String,
    title: String,
    workspace_root: String,
}

impl<C: Credentials> T3Client<C> {
    pub async fn projects(&self) -> Result<Vec<Project>, T3Error> {
        let mut projects = Vec::new();
        let mut cursor = 0;
        for _ in 0..MAX_PAGES {
            let arguments = json!({ "cursor": cursor, "limit": PAGE });
            let page: ProjectPage = self.call(Tool::Projects, arguments).await?;
            for row in page.projects {
                projects.push(row.project()?);
            }
            match page.next_cursor {
                Some(next) if next > cursor => cursor = next,
                Some(_) => return Err(T3Error::Unexpected),
                None => return Ok(projects),
            }
        }
        Err(T3Error::Unexpected)
    }
}

impl ProjectRow {
    fn project(self) -> Result<Project, T3Error> {
        Ok(Project {
            id: ProjectId::parse(&self.id).ok_or(T3Error::Unexpected)?,
            title: self.title,
            folder: self.workspace_root,
        })
    }
}
